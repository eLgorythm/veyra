//! Minimal TZif (zoneinfo) parsing — `Emulation.setTimezoneOverride`
//! (M147). Pure `std`: reads `/usr/share/zoneinfo/<name>`, parses
//! the transition table (RFC 8536), and answers the UTC offset for
//! a unix time. No dependency on the `time` crate — the offset is
//! all Boa's `Date` needs, via `HostHooks::local_timezone_offset_seconds`.
//!
//! Only the transition table is kept: offsets and DST flags per
//! transition. Abbreviations are not parsed — Boa's `Date` never
//! renders a zone name (its `TimeZoneString` is the numeric offset
//! only, `GMT-0500`), so there is nothing to render them with.

use std::cell::RefCell;
use std::fs;
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;

/// One zone's transition table: `(unix_time, utc_offset_seconds)`,
/// sorted ascending, plus the offset before the first transition.
#[derive(Debug, Clone)]
pub struct TzZone {
    transitions: Vec<(i64, i32)>,
    fallback_offset: i32,
    /// M207 A200-M34: POSIX TZ footer string governing times
    /// after the last explicit transition.
    footer: Option<PosixTz>,
}

/// Parsed POSIX TZ footer: `EST5EDT,M3.2.0,M11.1.0`.
#[derive(Debug, Clone)]
struct PosixTz {
    std_offset: i32,
    dst: Option<(i32, PosixRule, PosixRule)>,
}

#[derive(Debug, Clone, Copy)]
struct PosixRule {
    kind: RuleKind,
    /// Local wall-clock seconds into the rule day (may be
    /// negative or >= 86400 per POSIX).
    time: i64,
}

#[derive(Debug, Clone, Copy)]
enum RuleKind {
    JulianNoLeap(u32), // Jn, 1..=365
    ZeroBased(u32),    // n, 0..=365
    MonthWeekDay(u32, u32, u32), // Mm.w.d, d 0=Sunday
}

impl TzZone {
    /// The UTC offset (seconds) in force at `unix_seconds`.
    /// Binary search for the last transition at or before `t`;
    /// before the first transition, the fallback offset (the
    /// first non-DST type, per tzcode).
    pub fn offset_at(&self, unix_seconds: i64) -> i32 {
        // M207 A200-M34: past the last transition the POSIX
        // footer rules, not the final table entry forever.
        if let Some(footer) = &self.footer {
            let last = self.transitions.last().map(|(t, _)| *t);
            if last.map(|t| unix_seconds > t).unwrap_or(true) {
                return footer.offset_at(unix_seconds);
            }
        }
        match self.transitions.binary_search_by(|(t, _)| t.cmp(&unix_seconds)) {
            Ok(i) => self.transitions[i].1,
            Err(0) => self.fallback_offset,
            Err(i) => self.transitions[i - 1].1,
        }
    }

    /// Parse a TZif file's bytes. Both v1 (32-bit transitions)
    /// and v2/v3/v4 (64-bit) are accepted; for v2+, the v2 block
    /// is used (the v1 block is skipped, exactly as tzcode does).
    pub fn parse(data: &[u8]) -> Result<TzZone, String> {
        let mut cursor = Cursor::new(data);
        let (version, counts) = parse_header(&mut cursor)?;
        let v1 = parse_block(&mut cursor, false, &counts)?;
        if version >= b'2' {
            let (_version2, counts2) = parse_header(&mut cursor)?;
            let v2 = parse_block(&mut cursor, true, &counts2)?;
            // Footer: "\n<TZ string>\n" (RFC 8536 §3.3).
            let rest = &data[cursor.pos..];
            let footer = if rest.len() >= 2 && rest[0] == b'\n' {
                let text = String::from_utf8_lossy(&rest[1..]);
                let text = text.trim_end_matches('\n');
                if text.is_empty() {
                    None
                } else {
                    parse_posix_tz(text)
                }
            } else {
                None
            };
            let mut zone = build_zone(v2);
            zone.footer = footer;
            Ok(zone)
        } else {
            Ok(build_zone(v1))
        }
    }
}

/// The shared per-runtime override cell. `Rc<RefCell<..>>` —
/// the runtime and its host hooks live on the same thread, and
/// the cell is installed into the `Context` builder, so no
/// `Send` is needed (mirrors the `HostState` pattern in
/// veyra-js). `None` = system local time (Boa's default).
pub type TimezoneOverride = Rc<RefCell<Option<Arc<TzZone>>>>;

/// A fresh, empty override cell.
pub fn new_timezone_cell() -> TimezoneOverride {
    Rc::new(RefCell::new(None))
}

/// Install a zone NAME into a cell. An unparsable name clears
/// the override (`None`) — the caller (engine) validated the
/// name before forwarding, so this is unreachable in practice;
/// the engine keeps the name and retries on the next rebuild.
pub fn set_timezone_cell(cell: &TimezoneOverride, name: Option<&str>) {
    let zone = name.and_then(|n| load_zone(n).ok().map(Arc::new));
    *cell.borrow_mut() = zone;
}

/// Validate an IANA zone name and load it from the system
/// zoneinfo database. Rejects anything that is not a plain
/// relative zone name: empty, absolute, `..` segments, empty
/// segments, backslashes, NUL, or characters outside
/// `[A-Za-z0-9._+-/]` — a traversal guard, since the name is
/// joined onto `/usr/share/zoneinfo`.
pub fn load_zone(name: &str) -> Result<TzZone, String> {
    if name.is_empty() {
        return Err("empty timezone name".to_string());
    }
    if name.starts_with('/') || name.contains('\\') || name.contains('\0') {
        return Err(format!("invalid timezone name: {name:?}"));
    }
    if !name
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '+' | '.' | '/'))
    {
        return Err(format!("invalid timezone name: {name:?}"));
    }
    if name
        .split('/')
        .any(|seg| seg.is_empty() || seg == "." || seg == "..")
    {
        return Err(format!("invalid timezone name: {name:?}"));
    }
    let path = Path::new("/usr/share/zoneinfo").join(name);
    let data = fs::read(&path)
        .map_err(|e| format!("cannot read timezone {name:?}: {e}"))?;
    TzZone::parse(&data)
}

/// The six counts from a TZif header, in file order:
/// isutcnt, isstdcnt, leapcnt, timecnt, typecnt, charcnt.
type HeaderCounts = [u32; 6];

/// One parsed data block: transition times, their type indices,
/// and the ttinfo table `(gmtoff, isdst)`.
struct Block {
    times: Vec<i64>,
    indices: Vec<u8>,
    ttinfos: Vec<(i32, bool)>,
}

struct Cursor<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Cursor<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0 }
    }

    fn remaining(&self) -> usize {
        self.data.len().saturating_sub(self.pos)
    }

    fn take(&mut self, n: usize) -> Result<&'a [u8], String> {
        if self.remaining() < n {
            return Err("truncated TZif file".to_string());
        }
        let slice = &self.data[self.pos..self.pos + n];
        self.pos += n;
        Ok(slice)
    }

    fn u8(&mut self) -> Result<u8, String> {
        Ok(self.take(1)?[0])
    }

    fn u32(&mut self) -> Result<u32, String> {
        Ok(u32::from_be_bytes(self.take(4)?.try_into().unwrap()))
    }

    fn i32(&mut self) -> Result<i32, String> {
        Ok(i32::from_be_bytes(self.take(4)?.try_into().unwrap()))
    }

    fn i64(&mut self) -> Result<i64, String> {
        Ok(i64::from_be_bytes(self.take(8)?.try_into().unwrap()))
    }

    fn skip(&mut self, n: usize) -> Result<(), String> {
        self.take(n).map(|_| ())
    }
}

fn parse_header(cursor: &mut Cursor) -> Result<(u8, HeaderCounts), String> {
    if cursor.take(4)? != b"TZif" {
        return Err("not a TZif file".to_string());
    }
    let version = cursor.u8()?;
    if version != 0 && version != b'2' && version != b'3' && version != b'4' {
        return Err(format!("unsupported TZif version: {version}"));
    }
    cursor.skip(15)?;
    let counts = [
        cursor.u32()?,
        cursor.u32()?,
        cursor.u32()?,
        cursor.u32()?,
        cursor.u32()?,
        cursor.u32()?,
    ];
    Ok((version, counts))
}

fn parse_block(
    cursor: &mut Cursor,
    wide: bool,
    counts: &HeaderCounts,
) -> Result<Block, String> {
    let [isutcnt, isstdcnt, leapcnt, timecnt, typecnt, charcnt] = *counts;
    // No `with_capacity(count)` from the file's counts — a
    // corrupt file could claim billions; the loop below is
    // bounded by the file size (each item consumes bytes).
    let mut times = Vec::new();
    for _ in 0..timecnt {
        times.push(if wide { cursor.i64()? } else { cursor.i32()? as i64 });
    }
    let mut indices = Vec::new();
    for _ in 0..timecnt {
        indices.push(cursor.u8()?);
    }
    let mut ttinfos = Vec::new();
    for _ in 0..typecnt {
        let gmtoff = cursor.i32()?;
        let isdst = cursor.u8()? != 0;
        let _abbrind = cursor.u8()?;
        ttinfos.push((gmtoff, isdst));
    }
    cursor.skip(charcnt as usize)?;
    // Leap-second records: v1 is (i32 transition, i32
    // correction) = 8 bytes; v2+ is (i64, i32) = 12 bytes.
    let leap_record = if wide { 12 } else { 8 };
    cursor.skip(leapcnt as usize * leap_record)?;
    cursor.skip(isstdcnt as usize)?;
    cursor.skip(isutcnt as usize)?;
    Ok(Block {
        times,
        indices,
        ttinfos,
    })
}

fn build_zone(block: Block) -> TzZone {
    // Fallback (before the first transition): the first
    // non-DST type, else the first type, else UTC.
    let fallback_offset = block
        .ttinfos
        .iter()
        .find(|(_, isdst)| !*isdst)
        .or(block.ttinfos.first())
        .map(|(off, _)| *off)
        .unwrap_or(0);
    let mut transitions = Vec::with_capacity(block.times.len());
    for (time, index) in block.times.iter().zip(block.indices.iter()) {
        // A corrupt index (>= typecnt) is skipped, not trusted.
        if let Some((off, _)) = block.ttinfos.get(*index as usize) {
            transitions.push((*time, *off));
        }
    }
    TzZone {
        transitions,
        fallback_offset,
        footer: None,
    }
}

// ---------- POSIX TZ footer (M207 A200-M34) ----------

fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = ((m + 9) % 12) as i64;
    let doy = (153 * mp + 2) / 5 + d as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

fn is_leap(y: i64) -> bool {
    (y % 4 == 0 && y % 100 != 0) || y % 400 == 0
}

impl PosixRule {
    /// UTC instant of this rule in `year`, given the UTC offset
    /// in force before the transition.
    fn instant(&self, year: i64, offset_before: i32) -> i64 {
        let day = match self.kind {
            RuleKind::JulianNoLeap(n) => {
                // Feb 29 is never counted.
                let mut doy = n as i64 - 1;
                if is_leap(year) && n > 59 {
                    doy += 1;
                }
                days_from_civil(year, 1, 1) + doy
            }
            RuleKind::ZeroBased(n) => days_from_civil(year, 1, 1) + n as i64,
            RuleKind::MonthWeekDay(month, week, dow) => {
                let first = days_from_civil(year, month, 1);
                // Weekday of `first`: 1970-01-01 was Thursday (4).
                let first_dow = (first + 4).rem_euclid(7) as u32;
                let mut delta = (dow + 7 - first_dow) % 7 + (week - 1) * 7;
                // Week 5 = last occurrence: step back if past month end.
                let next_month = if month == 12 {
                    days_from_civil(year + 1, 1, 1)
                } else {
                    days_from_civil(year, month + 1, 1)
                };
                if first + delta as i64 >= next_month {
                    delta -= 7;
                }
                first + delta as i64
            }
        };
        day * 86400 + self.time - offset_before as i64
    }
}

impl PosixTz {
    fn offset_at(&self, unix_seconds: i64) -> i32 {
        let Some((dst_offset, start, end)) = &self.dst else {
            return self.std_offset;
        };
        let (year, _, _) = civil_from_days(unix_seconds.div_euclid(86400));
        // Evaluate transitions around the year so southern-
        // hemisphere rules (DST over New Year) resolve.
        let mut events: Vec<(i64, i32)> = Vec::new();
        for y in year - 1..=year + 1 {
            events.push((start.instant(y, self.std_offset), *dst_offset));
            events.push((end.instant(y, *dst_offset), self.std_offset));
        }
        events.sort();
        let mut offset = self.std_offset;
        for (t, off) in events {
            if unix_seconds >= t {
                offset = off;
            }
        }
        offset
    }
}

/// Parse `std offset [dst [offset] [,start[/time],end[/time]]]`.
/// POSIX offsets are what you ADD to local time to get UTC, so
/// the UTC offset is their negation.
fn parse_posix_tz(text: &str) -> Option<PosixTz> {
    let bytes = text.as_bytes();
    let mut pos = 0usize;
    fn parse_name(bytes: &[u8], pos: &mut usize) -> Option<()> {
        if bytes.get(*pos) == Some(&b'<') {
            let end = bytes[*pos..].iter().position(|&b| b == b'>')?;
            *pos += end + 1;
            return Some(());
        }
        let start = *pos;
        while *pos < bytes.len() && bytes[*pos].is_ascii_alphabetic() {
            *pos += 1;
        }
        if *pos - start >= 3 {
            Some(())
        } else {
            None
        }
    }
    fn parse_hms(bytes: &[u8], pos: &mut usize) -> Option<i64> {
        let mut sign = 1i64;
        if bytes.get(*pos) == Some(&b'-') {
            sign = -1;
            *pos += 1;
        } else if bytes.get(*pos) == Some(&b'+') {
            *pos += 1;
        }
        let mut parts = [0i64; 3];
        for (i, part) in parts.iter_mut().enumerate() {
            let start = *pos;
            let mut value = 0i64;
            while *pos < bytes.len() && bytes[*pos].is_ascii_digit() {
                value = value * 10 + (bytes[*pos] - b'0') as i64;
                *pos += 1;
            }
            if *pos == start {
                return None;
            }
            *part = value;
            if i < 2 && bytes.get(*pos) == Some(&b':') {
                *pos += 1;
            } else {
                break;
            }
        }
        Some(sign * (parts[0] * 3600 + parts[1] * 60 + parts[2]))
    }
    fn parse_rule(bytes: &[u8], pos: &mut usize) -> Option<PosixRule> {
        let kind = if bytes.get(*pos) == Some(&b'J') {
            *pos += 1;
            let start = *pos;
            let mut n = 0u32;
            while *pos < bytes.len() && bytes[*pos].is_ascii_digit() {
                n = n * 10 + (bytes[*pos] - b'0') as u32;
                *pos += 1;
            }
            if *pos == start || !(1..=365).contains(&n) {
                return None;
            }
            RuleKind::JulianNoLeap(n)
        } else if bytes.get(*pos) == Some(&b'M') {
            *pos += 1;
            let mut nums = [0u32; 3];
            for (i, num) in nums.iter_mut().enumerate() {
                let start = *pos;
                let mut n = 0u32;
                while *pos < bytes.len() && bytes[*pos].is_ascii_digit() {
                    n = n * 10 + (bytes[*pos] - b'0') as u32;
                    *pos += 1;
                }
                if *pos == start {
                    return None;
                }
                *num = n;
                if i < 2 {
                    if bytes.get(*pos) != Some(&b'.') {
                        return None;
                    }
                    *pos += 1;
                }
            }
            if !(1..=12).contains(&nums[0]) || !(1..=5).contains(&nums[1]) || nums[2] > 6 {
                return None;
            }
            RuleKind::MonthWeekDay(nums[0], nums[1], nums[2])
        } else {
            let start = *pos;
            let mut n = 0u32;
            while *pos < bytes.len() && bytes[*pos].is_ascii_digit() {
                n = n * 10 + (bytes[*pos] - b'0') as u32;
                *pos += 1;
            }
            if *pos == start || n > 365 {
                return None;
            }
            RuleKind::ZeroBased(n)
        };
        let time = if bytes.get(*pos) == Some(&b'/') {
            *pos += 1;
            parse_hms(bytes, pos)?
        } else {
            2 * 3600
        };
        Some(PosixRule { kind, time })
    }

    parse_name(bytes, &mut pos)?;
    let std_offset = -(parse_hms(bytes, &mut pos)? as i32);
    if pos >= bytes.len() {
        return Some(PosixTz { std_offset, dst: None });
    }
    parse_name(bytes, &mut pos)?;
    // Optional DST offset; a comma starts the rules instead.
    let dst_offset = if pos < bytes.len() && bytes[pos] != b',' {
        -(parse_hms(bytes, &mut pos)? as i32)
    } else {
        std_offset + 3600
    };
    let (start, end) = if pos < bytes.len() && bytes[pos] == b',' {
        pos += 1;
        let start = parse_rule(bytes, &mut pos)?;
        if bytes.get(pos) != Some(&b',') {
            return None;
        }
        pos += 1;
        let end = parse_rule(bytes, &mut pos)?;
        (start, end)
    } else {
        // No rules: tzcode default (second Sunday of March /
        // first Sunday of November, 02:00).
        (
            PosixRule { kind: RuleKind::MonthWeekDay(3, 2, 0), time: 7200 },
            PosixRule { kind: RuleKind::MonthWeekDay(11, 1, 0), time: 7200 },
        )
    };
    Some(PosixTz {
        std_offset,
        dst: Some((dst_offset, start, end)),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(name: &str) -> Vec<u8> {
        fs::read(Path::new("/usr/share/zoneinfo").join(name))
            .unwrap_or_else(|e| panic!("fixture {name} missing: {e}"))
    }

    #[test]
    fn new_york_offsets() {
        let zone = TzZone::parse(&fixture("America/New_York")).unwrap();
        // 2026-01-15 12:00 UTC: EST, UTC-5.
        assert_eq!(zone.offset_at(1768478400), -5 * 3600);
        // 2026-07-15 12:00 UTC: EDT, UTC-4.
        assert_eq!(zone.offset_at(1784116800), -4 * 3600);
    }

    #[test]
    fn jakarta_offset() {
        let zone = TzZone::parse(&fixture("Asia/Jakarta")).unwrap();
        // WIB, UTC+7, no DST.
        assert_eq!(zone.offset_at(1768478400), 7 * 3600);
        assert_eq!(zone.offset_at(1784116800), 7 * 3600);
    }

    #[test]
    fn utc_offset() {
        let zone = TzZone::parse(&fixture("UTC")).unwrap();
        assert_eq!(zone.offset_at(0), 0);
        assert_eq!(zone.offset_at(1768478400), 0);
    }

    #[test]
    fn posix_footer_governs_future() {
        // M207 A200-M34: beyond the last explicit transition
        // (~2037) the footer EST5EDT,M3.2.0,M11.1.0 rules:
        // July 2045 is EDT (-4), January 2045 is EST (-5).
        let zone = TzZone::parse(&fixture("America/New_York")).unwrap();
        assert_eq!(zone.offset_at(2383684800), -4 * 3600); // 2045-07-15 UTC
        assert_eq!(zone.offset_at(2368094400), -5 * 3600); // 2045-01-15 UTC
        // Southern hemisphere: Sydney footer AEDT over New Year.
        let syd = TzZone::parse(&fixture("Australia/Sydney")).unwrap();
        assert_eq!(syd.offset_at(2368094400), 11 * 3600);
        assert_eq!(syd.offset_at(2383684800), 10 * 3600);
    }

    #[test]
    fn load_rejects_traversal() {
        assert!(load_zone("").is_err());
        assert!(load_zone("/etc/passwd").is_err());
        assert!(load_zone("../etc/passwd").is_err());
        assert!(load_zone("America/../etc/passwd").is_err());
        assert!(load_zone("America//New_York").is_err());
        assert!(load_zone("America\\New_York").is_err());
        assert!(load_zone("No/Such/Zone").is_err());
    }

    #[test]
    fn load_accepts_real_zones() {
        assert!(load_zone("America/New_York").is_ok());
        assert!(load_zone("Asia/Jakarta").is_ok());
        assert!(load_zone("UTC").is_ok());
    }

    #[test]
    fn parse_rejects_garbage() {
        assert!(TzZone::parse(b"not a tzif file at all").is_err());
        assert!(TzZone::parse(b"TZif").is_err());
        assert!(TzZone::parse(&[]).is_err());
    }
}

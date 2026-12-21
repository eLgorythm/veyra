#!/bin/bash
# T9-09.3: guard binary deps korup (Exec format error).
# Gejala (re-run 9 fase 1): file di target/debug/deps korup ->
# cargo test gagal "Exec format error", tally fase turun 1
# (1963 vs 1964) terlihat seperti regresi. Pemulihan: hapus file
# deps yang disebut log, relink via rerun target itu sekali.
# Usage: battery-corrupt-deps-guard.sh <battery-log> <rerun-cmd...>
#   Tanpa Exec format error di log: exit 0, tidak melakukan apa2.
#   Ada: hapus path deps yang terdeteksi (hanya di bawah
#   target/*/deps/), jalankan <rerun-cmd...> sekali, exit =
#   exit rerun. Tally pemanggil wajib menandai rerun ini.
set -u
LOG=${1:?usage: battery-corrupt-deps-guard.sh <battery-log> <rerun-cmd...>}
shift
if ! grep -q "Exec format error" "$LOG"; then
  echo "CORRUPT-DEPS: clean (no Exec format error in $LOG)"
  exit 0
fi
paths=$(grep -oE '[^[:space:]"]*/target/(debug|release)/deps/[^[:space:]"]+' "$LOG" | sort -u)
removed=""
for p in $paths; do
  case "$p" in
    */target/debug/deps/*|*/target/release/deps/*)
      if [ -f "$p" ]; then rm -f "$p" && removed="$removed $p"; fi
      ;;
  esac
done
echo "CORRUPT-DEPS: Exec format error in $LOG; removed:${removed:- (none found)}"
echo "CORRUPT-DEPS: relink+rerun once: $*"
"$@"
rc=$?
echo "CORRUPT-DEPS: rerun exit=$rc (tally must mark this rerun)"
exit $rc

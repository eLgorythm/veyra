#!/bin/bash
# Battery timing-flake policy driver (re-run 8 T8-11).
# Policy: docs/TESTING_FLAKE_POLICY.md. Known probe-noise flake
# class: segmentation_subcounters_partition,
# timings_recorded_for_simple_page, m12_probe_layouts
# (+ drifted name m12_probe_layouts_stay_out_of_phases, re-run 9).
# Usage: battery-flake-rerun.sh <battery-log> <rerun-cmd...>
#   Scans <battery-log> for FAILED tests. If every failure is in
#   the known flake class, reruns ONLY those tests once via
#   <rerun-cmd...> (the command receives the test names as
#   extra args) and reports FLAKE-CONFIRMED separately from real
#   failures. Any failure outside the class: REAL-FAILURE, no
#   rerun masking. Exit 0 = clean or flake-confirmed; 1 = real.
set -u
LOG=${1:?usage: battery-flake-rerun.sh <battery-log> <rerun-cmd...>}
shift
# T9-09.2: pencocokan tahan drift nama — base cocok bila sama
# persis ATAU berawalan "<known>_" (rename m12_probe_layouts ->
# m12_probe_layouts_stay_out_of_phases re-run 9 tidak lagi butuh
# edit daftar). Prefix tanpa underscore TIDAK cocok (nama lain).
KNOWN="segmentation_subcounters_partition timings_recorded_for_simple_page m12_probe_layouts"
failed=$(grep -E '^test .* \.\.\. FAILED$' "$LOG" | sed -E 's/^test (.*) \.\.\. FAILED$/\1/' | sort -u)
if [ -z "$failed" ]; then
  echo "BATTERY-FLAKE: clean (no FAILED in $LOG)"
  exit 0
fi
real=""
flake=""
for t in $failed; do
  base=${t##*::}
  is_flake=0
  for k in $KNOWN; do
    case "$base" in
      "$k"|"$k"_*) is_flake=1 ;;
    esac
  done
  if [ "$is_flake" = 1 ]; then flake="$flake $t"; else real="$real $t"; fi
done
if [ -n "$real" ]; then
  echo "BATTERY-FLAKE: REAL-FAILURE outside flake class:$real"
  [ -n "$flake" ] && echo "BATTERY-FLAKE: also flake-class:$flake (not rerun; real failure dominates)"
  exit 1
fi
echo "BATTERY-FLAKE: flake-class failures only:$flake — rerunning once sequentially"
# shellcheck disable=SC2086
if "$@" $flake; then
  echo "BATTERY-FLAKE: FLAKE-CONFIRMED (rerun green):$flake"
  exit 0
else
  echo "BATTERY-FLAKE: REAL-FAILURE (flake-class rerun still red):$flake"
  exit 1
fi

#!/bin/sh
# Downloads a subset of the SingleStepTests 65x02 vectors (MIT licensed,
# https://github.com/SingleStepTests/65x02) into tests/external/, which is
# git-ignored. Only the first $COUNT tests of each opcode are kept, fetched with
# HTTP range requests so the full ~1 GB set is never downloaded.
#
# The HuC6280's base instruction set matches the Rockwell 65C02 (it has
# BBR/BBS/RMB/SMB but not WAI/STP), so that variant is used.
set -eu

COUNT=${COUNT:-1000}
VARIANT=rockwell65c02
# A fixed commit, so the vectors never change under the tests.
COMMIT=${COMMIT:-2f6980a2d95757486c7bee24355c360e40e2a224}
BASE="https://raw.githubusercontent.com/SingleStepTests/65x02/$COMMIT/$VARIANT/v1"
DEST="$(cd "$(dirname "$0")/.." && pwd)/tests/external/65x02/$VARIANT"
# One test per line, a few hundred bytes each; this range always covers $COUNT.
BYTES=$((COUNT * 700))

mkdir -p "$DEST"
for i in $(seq 0 255); do
    op=$(printf '%02x' "$i")
    out="$DEST/$op.json"
    [ -s "$out" ] && continue
    tmp="$out.part"
    curl -fsS -r "0-$((BYTES - 1))" "$BASE/$op.json" -o "$tmp"
    # Line 1 is "[", then one test per line ending in "},". Keep complete lines
    # only, drop the comma after the last one, and close the array.
    {
        echo "["
        sed -n "2,$((COUNT + 1))p" "$tmp" | sed '$ s/},$/}/'
        echo "]"
    } > "$out"
    rm -f "$tmp"
    printf '%s ' "$op"
done
echo
echo "Saved to $DEST"

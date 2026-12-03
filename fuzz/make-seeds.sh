#!/bin/sh
# Writes starting inputs for the fuzz targets into fuzz/corpus/ (ignored by
# git), made from synthetic data only. With MAME's chdman installed, also a
# small CHD for the chd target.
set -e
cd "$(dirname "$0")/.."
cargo run -q -p posthu-core --example fuzz_seeds -- fuzz/corpus
if command -v chdman > /dev/null; then
    mkdir -p fuzz/corpus/chd
    chdman createcd -f -i fuzz/corpus/chd-source/disc.cue -o fuzz/corpus/chd/disc.chd > /dev/null
else
    echo "chdman not found: the chd target starts from nothing"
fi
rm -rf fuzz/corpus/chd-source

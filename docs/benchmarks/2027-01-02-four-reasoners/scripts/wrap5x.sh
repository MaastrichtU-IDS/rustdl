#!/usr/bin/env bash
# One classification by reasoner $ARM (R rustdl, K Konclude, H HermiT, M KM). Hierarchy to <ont>.out.
set -u; P=$HOME/rustdl/peers; F=$HOME/rustdl/sweeps/cmp4; MEM=${MEMGB:-8}; CAP=${CAPS:-60}
[ "${1:-}" = --version ] && { echo "cmp4 $ARM"; exit 0; }
n=$HARNESS_OUT_DIR/$(basename "${1%.*}"); mkdir -p "$HARNESS_OUT_DIR"; kb=$((MEM*1024*1024))
case $ARM in
R) export RAYON_NUM_THREADS=1; exec python3 -I $F/run4.py $CAP $kb $n.meta $n.out $n.err $F/bin/rustdl-0.10.0-release classify --json "$1";;
K) export LD_LIBRARY_PATH=$P/lib; cd $P/Konclude-v0.7.0-*; exec python3 -I $F/run4.py $CAP $kb $n.meta $n.log $n.err ./Binaries/Konclude classification -i "$1" -o $n.out;;
H) exec python3 -I $F/run4.py $CAP 0 $n.meta $n.log $n.err $P/jdk-17*/bin/java -Xmx${MEM}g -Dfile.encoding=UTF-8 -cp $P/robot.jar org.semanticweb.HermiT.cli.CommandLine -c -o $n.out "$1";;
M) exec python3 -I $F/run4.py $CAP $kb $n.meta $n.out $n.err $P/km/km-v217-ecf24bc9/km classify --route auto --iris full ${KMX:-} "$1";;
esac

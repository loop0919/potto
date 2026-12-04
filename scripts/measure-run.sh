#!/usr/bin/env bash
# potto run の「編集した後のコンパイル」の時間を、最適化の段（-O0/-O1/-O2）ごとに測る。
# 使い方：cargo build --release してから bash scripts/measure-run.sh
# 一時的なキャッシュを使い、実際のキャッシュには触らない。
set -euo pipefail
cd "$(dirname "$0")/.."
potto="$PWD/target/release/potto"
[ -x "$potto" ] || { echo "先に cargo build --release をしてください" >&2; exit 1; }
programs=(tests/programs/hello.pto tests/programs/functions.pto)
runs=5
cache=$(mktemp -d)
trap 'rm -rf "$cache"' EXIT
export POTTO_CACHE_DIR="$cache"

now() { date +%s.%N; }
median() { sort -n | awk '{a[NR]=$1} END {print a[int((NR+1)/2)]}'; }

printf '| 最適化 |'; for p in "${programs[@]}"; do printf ' %s |' "$(basename "$p")"; done; printf '\n'
printf '| --- |'; for _ in "${programs[@]}"; do printf ' --- |'; done; printf '\n'
for opt in 0 1 2; do
    export POTTO_RUN_OPT=$opt
    # ヘッダーの事前コンパイルを済ませる（キャッシュなしの1回目）。
    for p in "${programs[@]}"; do POTTO_NO_BIN_CACHE=1 "$potto" run "$p" </dev/null >/dev/null 2>&1 || true; done
    printf '| -O%s |' "$opt"
    for p in "${programs[@]}"; do
        times=""
        for _ in $(seq $runs); do
            s=$(now)
            POTTO_NO_BIN_CACHE=1 "$potto" run "$p" </dev/null >/dev/null 2>&1 || true
            e=$(now)
            times+="$(awk -v a="$s" -v b="$e" 'BEGIN{print b-a}')"$'\n'
        done
        printf ' %.3f |' "$(printf '%s' "$times" | median)"
    done
    printf '\n'
done

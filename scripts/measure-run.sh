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

# 失敗したら、速く見える偽の時間を出さないように、スクリプトごと止める。
run_once() {
    local status=0
    POTTO_NO_BIN_CACHE=1 "$potto" run "$1" </dev/null >/dev/null || status=$?
    if [ "$status" -ne 0 ]; then
        echo "$2で失敗しました：-O$opt、$1（終了コード $status）" >&2
        exit 1
    fi
}

printf '| 最適化 |'; for p in "${programs[@]}"; do printf ' %s |' "$(basename "$p")"; done; printf '\n'
printf '| --- |'; for _ in "${programs[@]}"; do printf ' --- |'; done; printf '\n'
for opt in 0 1 2; do
    export POTTO_RUN_OPT=$opt
    # ヘッダーの事前コンパイルを済ませる（キャッシュなしの1回目）。
    for p in "${programs[@]}"; do run_once "$p" ウォームアップ; done
    printf '| -O%s |' "$opt"
    for p in "${programs[@]}"; do
        times=""
        for _ in $(seq $runs); do
            s=$(now)
            run_once "$p" 計測
            e=$(now)
            times+="$(awk -v a="$s" -v b="$e" 'BEGIN{print b-a}')"$'\n'
        done
        printf ' %.3f |' "$(printf '%s' "$times" | median)"
    done
    printf '\n'
done

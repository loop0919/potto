// SPDX-License-Identifier: CC0-1.0
// run_main の中で深さ 10^6 の再帰をして、落ちずに戻ることを確かめる。
#include "potto.hpp"

// 呼び出しから戻った後に volatile の局所変数を読むので、g++ はこの再帰をループに直せない。
static pt::i64 sum_to(pt::i64 n) {
  volatile pt::i64 here = n;
  if (n == 0) return 0;
  pt::i64 rest = sum_to(n - 1);
  return rest + here;
}

static int body() {
  pt::print(" ", "\n", sum_to(1000000));
  return 0;
}

int main() { return pt::run_main(body); }

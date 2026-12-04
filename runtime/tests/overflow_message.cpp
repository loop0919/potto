// SPDX-License-Identifier: CC0-1.0
// 桁あふれの文言と終了コードを確かめる。tests/runtime.rs が POTTO_CHECKED=1 でコンパイルして動かす。
#include "potto.hpp"

int main() {
  pt::cur_line = 7;
  pt::file_name = "x.pto";
  pt::mul(1LL << 62, 4);
}

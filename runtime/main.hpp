// SPDX-License-Identifier: CC0-1.0
// potto.hpp から読み込む部品で、単独では完結しない（ほかの部品を potto.hpp の順に前提とする）。
// プログラムの入り口。深い再帰でも落ちないように、大きなスタックを持つスレッドで動かす。
#pragma once
#include "io.hpp"

namespace pt {

namespace detail {
struct MainArgs {
  int (*body)();
  int result;
};

// body を呼ぶ。C++ の例外（メモリの確保の失敗 std::bad_alloc、大きすぎる文字列の std::length_error など）は、
// 異常終了させずに実行時エラーにする。ランタイムがほかの例外を投げることはないが、来たら同じ文言で止める。
inline int call_body(int (*body)()) {
  try {
    return body();
  } catch (const std::exception&) {
    fail(msg::out_of_memory);
  }
}

inline void* run_body(void* p) {
  auto* args = static_cast<MainArgs*>(p);
  args->result = call_body(args->body);
  return nullptr;
}
}  // namespace detail

// 1 GiB のスタックを持つスレッドで body を動かし、出力を送り出して、body の戻り値を終了コードにして終わる。
// スレッドを作れなければ、その場で body を呼ぶ。
// 戻らずに std::_Exit で終わるので、モジュールの変数（静的なグローバル変数）は壊さない。壊すと、長いオブジェクトの
// 連なり（10^6 個をつないだリストなど）を、8 MiB のスタックのメインスレッドで深く再帰して解放し、出力の後に
// 落ちる。fail と exit も同じく std::_Exit で終わる。
[[noreturn]] inline int run_main(int (*body)()) {
  detail::MainArgs args{body, 0};
  bool ran = false;
  pthread_attr_t attr;
  if (pthread_attr_init(&attr) == 0) {
    if (pthread_attr_setstacksize(&attr, std::size_t{1} << 30) == 0) {
      pthread_t thread;
      if (pthread_create(&thread, &attr, detail::run_body, &args) == 0) {
        pthread_join(thread, nullptr);
        ran = true;
      }
    }
    pthread_attr_destroy(&attr);
  }
  if (!ran) args.result = detail::call_body(body);
  flush();
  std::fflush(nullptr);  // ランタイムは C の stdio に書かないが、念のため
  std::_Exit(args.result);
}

}  // namespace pt

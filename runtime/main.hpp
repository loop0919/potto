// SPDX-License-Identifier: CC0-1.0
// プログラムの入り口。深い再帰でも落ちないように、大きなスタックを持つスレッドで動かす。
#pragma once
#include "io.hpp"

namespace pt {

namespace detail {
struct MainArgs {
  int (*body)();
  int result;
};

inline void* run_body(void* p) {
  auto* args = static_cast<MainArgs*>(p);
  args->result = args->body();
  return nullptr;
}
}  // namespace detail

// 1 GiB のスタックを持つスレッドで body を動かし、出力を送り出して body の戻り値を返す。
// スレッドを作れなければ、その場で body を呼ぶ。
inline int run_main(int (*body)()) {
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
  if (!ran) args.result = body();
  flush();
  return args.result;
}

}  // namespace pt

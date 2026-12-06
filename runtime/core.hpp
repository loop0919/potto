// SPDX-License-Identifier: CC0-1.0
// potto.hpp から読み込む部品で、単独では完結しない（flush は io.hpp で定義する）。
// potto のランタイムの土台：型、実行時エラー、利用者に見せる文言。
#pragma once
// a * b + c を FMA（丸めが1回）にまとめない。Python は掛け算と足し算を別々に丸めるので、
// -march=native（AtCoder）で FMA を使うと結果が変わる。標準ライブラリにも同じ設定を効かせるため、
// どの #include よりも前に置く。
#pragma GCC optimize("fp-contract=off")
#include <bits/stdc++.h>
#include <poll.h>
#include <pthread.h>
#include <unistd.h>

// 1 なら桁あふれ・範囲外の添字・assert を検査する（potto run）。0 なら検査しない（potto build）。
#ifndef POTTO_CHECKED
#define POTTO_CHECKED 0
#endif

namespace pt {

using i64 = std::int64_t;
using u64 = std::uint64_t;
using f64 = double;
using Str = std::string;
struct None {};
// None == None は True（None を含むタプルの == にも使う）。!= は C++ が == から作る。
constexpr bool operator==(None, None) noexcept { return true; }

inline constexpr bool checked = POTTO_CHECKED != 0;
inline int cur_line = 0;
inline const char* file_name = "main.pto";

inline void flush();  // io.hpp で定義する

// 実行時に利用者に見せる文言。ランタイムの中の文言はすべてここに置く。
namespace msg {
inline constexpr std::string_view overflow = "整数があふれました";
inline constexpr std::string_view zero_div = "0 で割りました";
inline constexpr std::string_view eof = "入力が足りません";
inline constexpr std::string_view negative_int_pow = "int の負の指数は使えません（float にしてください）";
inline constexpr std::string_view range_step_zero = "range の step に 0 は使えません";
inline constexpr std::string_view slice_step_zero = "スライスの step に 0 は使えません";
inline constexpr std::string_view negative_shift = "負の数でシフトできません";
inline constexpr std::string_view ord_not_one_char = "ord には1文字の文字列を渡してください";
inline constexpr std::string_view assert_failed = "assert が失敗しました";
inline constexpr std::string_view pow_no_inverse = "pow の逆元がありません";
inline constexpr std::string_view negative_float_pow = "負の数を小数で累乗できません";
inline constexpr std::string_view float_overflow = "小数があふれました";
inline constexpr std::string_view out_of_memory = "メモリが足りません";
inline constexpr std::string_view func_unset = "関数を入れる前の変数を呼びました";
inline constexpr std::string_view unset_object = "オブジェクトを入れる前の変数を使いました";

inline constexpr std::string_view pop_empty = "空のリストから取り出せません";
// a.sort(key=) の key が、並べているリストを変えた（Python の ValueError: list modified during sort）。
inline constexpr std::string_view list_changed_in_sort = "並べ替えの途中でリストを変えました";

inline Str str_index_out_of_range(i64 i, i64 n) {
  return "添字 " + std::to_string(i) + " は長さ " + std::to_string(n) + " の文字列の範囲外です";
}
inline Str list_index_out_of_range(i64 i, i64 n) {
  return "添字 " + std::to_string(i) + " は長さ " + std::to_string(n) + " のリストの範囲外です";
}
// r は Python の repr。
inline Str not_in_list(std::string_view r) { return "リストにない値です：" + Str(r); }
// r は Python の repr。
inline Str key_not_in_dict(std::string_view r) { return "辞書にないキーです：" + Str(r); }
// r は Python の repr。
inline Str str_not_found(std::string_view r) { return "文字列の中に " + Str(r) + " がありません"; }
inline constexpr std::string_view split_empty_sep = "split に空の区切りは使えません";
inline constexpr std::string_view fill_not_one_byte = "詰め文字は1バイトの文字列にしてください";
inline Str not_in_set(std::string_view r) { return "集合にない要素です：" + Str(r); }
inline constexpr std::string_view dict_changed_in_iteration = "繰り返しの途中で辞書のキーを足したり消したりしました";
inline constexpr std::string_view set_changed_in_iteration = "繰り返しの途中で集合の要素を足したり消したりしました";
// f は min か max。
inline Str empty_min_max(std::string_view f) { return Str(f) + " に空の並びを渡しました"; }
inline Str unpack_count(i64 expected, i64 actual) {
  return "値の数が合いません（" + std::to_string(expected) + " 個のところに " + std::to_string(actual) + " 個）";
}
// 繰り返しの値の分解で、要素が expected 個より多い（数えるのは expected + 1 個まで。Python と同じく残りは取り出さない）。
inline Str unpack_too_many(i64 expected) {
  return "値の数が合いません（" + std::to_string(expected) + " 個のところに " + std::to_string(expected + 1) + " 個以上）";
}
inline Str bad_int(std::string_view s) { return "\"" + Str(s) + "\" は整数として読めません"; }
inline Str bad_float(std::string_view s) { return "\"" + Str(s) + "\" は小数として読めません"; }
inline Str chr_out_of_range(i64 i) { return "chr の引数 " + std::to_string(i) + " が範囲外です"; }
// x は Python の repr（inf、-inf、nan）。
inline Str float_to_int(std::string_view x) { return Str(x) + " は整数にできません"; }
inline Str assert_failed_with(std::string_view m) { return Str(assert_failed) + "：" + Str(m); }
inline Str bad_int_base(i64 base) {
  return "int の基数 " + std::to_string(base) + " が範囲外です（0 か 2 から 36 にしてください）";
}
}  // namespace msg

namespace detail {
// fd がノンブロッキングで、読み書きできる状態になっていないとき（EAGAIN）に、なるまで待つ。
inline void wait_fd(int fd, short events) {
  pollfd p{fd, events, 0};
  ::poll(&p, 1, -1);  // EINTR で戻っても、呼び出し側がもう一度読み書きを試す
}

// fd に n バイトをすべて書く。短い書き込み・EINTR・EAGAIN は続きを書き、ほかの失敗（EPIPE など）ではあきらめる。
inline void write_all(int fd, const char* p, std::size_t n) {
  while (n > 0) {
    const ssize_t w = ::write(fd, p, n);
    if (w > 0) {
      p += w;
      n -= static_cast<std::size_t>(w);
    } else if (w < 0 && errno == EINTR) {
      continue;
    } else if (w < 0 && (errno == EAGAIN || errno == EWOULDBLOCK)) {
      wait_fd(fd, POLLOUT);
    } else {
      return;
    }
  }
}
}  // namespace detail

// 出力を送り出してから "{file}:{line}: 実行時エラー: {msg}" を標準エラーに出し、終了コード 1 で終わる。
// 行がわからない（cur_line が 0。build は行を記録しない）ときは "{file}: 実行時エラー: {msg}"。
[[noreturn, gnu::cold, gnu::noinline]] inline void fail(std::string_view m) {
  flush();
  Str s = file_name;
  if (cur_line != 0) {
    s += ':';
    s += std::to_string(cur_line);
  }
  s += ": 実行時エラー: ";
  s += m;
  s += '\n';
  detail::write_all(2, s.data(), s.size());
  std::_Exit(1);
}

namespace detail {
[[noreturn, gnu::cold, gnu::noinline]] inline void overflow() { fail(msg::overflow); }
[[noreturn, gnu::cold, gnu::noinline]] inline void zero_div() { fail(msg::zero_div); }
}  // namespace detail

// 関数から戻るときに、呼び出し元の行に戻す（potto run が関数の本体の先頭に置く）。
// 戻った後の式で止まったときに、呼び出し元の行を示すためである。
struct LineGuard {
  int saved = cur_line;
  ~LineGuard() { cur_line = saved; }
};

// 関数の値を入れるモジュールの変数（std::function）の初めの値。代入より前に def の中から呼ぶと（Python の
// NameError）、空の std::function の例外の代わりに、呼んだ行で止まる。
template <class F>
struct UnsetFunc;
template <class R, class... P>
struct UnsetFunc<std::function<R(P...)>> {
  static std::function<R(P...)> make() {
    return [](P...) -> R { fail(msg::func_unset); };
  }
};
template <class F>
F unset_func() {
  return UnsetFunc<F>::make();
}

}  // namespace pt

// 実行中の行を記録する（potto run が各文の前に出す）。
#define POTTO_LINE(n) (::pt::cur_line = (n))

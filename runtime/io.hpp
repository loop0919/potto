// SPDX-License-Identifier: CC0-1.0
// potto.hpp から読み込む部品で、単独では完結しない（ほかの部品を potto.hpp の順に前提とする）。
// 標準入出力。どちらも read(2)・write(2) と自前のバッファで行う。
// 出力は、標準入力から読み込む直前・exit・fail・run_main の終わりに送り出す（インタラクティブ問題で止まらないように）。
#pragma once
#include "float.hpp"
#include "int.hpp"
#include "list.hpp"

namespace pt {

namespace detail {
inline constexpr std::size_t out_cap = std::size_t{1} << 16;
inline char out_buf[out_cap];
inline std::size_t out_len = 0;

inline void out_write(const char* p, std::size_t n) {
  if (n > out_cap - out_len) {
    flush();
    if (n >= out_cap) {
      write_all(1, p, n);
      return;
    }
  }
  std::memcpy(out_buf + out_len, p, n);
  out_len += n;
}

inline constexpr std::size_t in_cap = std::size_t{1} << 16;
inline char in_buf[in_cap];
inline std::size_t in_pos = 0;
inline std::size_t in_len = 0;
inline bool in_eof = false;
// 直前の読み込みがトークンだったか。そうなら input_line() は、その行の残りが空白だけのとき次の行から読む。
inline bool after_token = false;

// バッファを読み切ったときに呼び、読み足す。読めたら true、入力の終わりなら false。
inline bool in_fill() {
  if (in_eof) return false;
  flush();
  for (;;) {
    const ssize_t r = ::read(0, in_buf, in_cap);
    if (r > 0) {
      in_pos = 0;
      in_len = static_cast<std::size_t>(r);
      return true;
    }
    if (r < 0 && errno == EINTR) continue;
    if (r < 0 && (errno == EAGAIN || errno == EWOULDBLOCK)) {  // ノンブロッキングでまだ届いていない
      wait_fd(0, POLLIN);
      continue;
    }
    in_eof = true;  // ほかの失敗は入力の終わりとして扱う
    return false;
  }
}

// トークンを区切る空白。Python の str.split() が ASCII で区切る文字と同じ（\r と \x1c〜\x1f を含む）。
inline bool is_token_space(char c) { return c == ' ' || (c >= '\t' && c <= '\r') || (c >= '\x1c' && c <= '\x1f'); }
}  // namespace detail

inline void flush() {
  detail::write_all(1, detail::out_buf, detail::out_len);
  detail::out_len = 0;
}

// 空白で区切られた次のトークン。なければ止まる。
inline Str read_token() {
  using namespace detail;
  for (;;) {
    if (in_pos == in_len && !in_fill()) fail(msg::eof);
    if (!is_token_space(in_buf[in_pos])) break;
    ++in_pos;
  }
  Str tok;
  for (;;) {
    const std::size_t start = in_pos;
    while (in_pos < in_len && !is_token_space(in_buf[in_pos])) ++in_pos;
    tok.append(in_buf + start, in_pos - start);
    if (in_pos < in_len || !in_fill()) break;
  }
  after_token = true;
  return tok;
}

inline i64 read_int() { return int_from_str(read_token()); }
inline f64 read_float() { return float_from_str(read_token()); }

namespace detail {
// read_list が先に取る領域の、要素の数の上限。数が入力より大きいとき（入力の誤り）に、メモリの確保で止まらずに
// 「入力が足りません」で止まるように。上限を超える数は、リストが伸びるにまかせる。
inline constexpr i64 read_list_reserve = i64{1} << 20;
}  // namespace detail

// input: の [T; n]。read() を n 回呼び、読んだ順にリストにする。n が 0 以下なら空のリスト（Python の range(n) と同じ）。
// n は呼ぶ側が先に1回だけ評価して渡す。
template <class F>
List<std::invoke_result_t<F&>> read_list(i64 n, F read) {
  List<std::invoke_result_t<F&>> r;
  if (n > 0) r.reserve(std::min(n, detail::read_list_reserve));
  for (i64 k = 0; k < n; ++k) r.append(read());
  return r;
}

// input()。次の1行を、末尾の \n と、その前の \r を除いて返す。最後の行は改行がなくてもよい。
// トークンを読んだ直後は、その行の残りが空白だけなら次の行を返し、空白以外があれば残りをそのまま返す。
inline Str input_line() {
  using namespace detail;
  Str line;
  if (after_token) {
    after_token = false;
    for (;;) {
      if (in_pos == in_len && !in_fill()) fail(msg::eof);  // 残りは空白だけで、次の行がない
      const char c = in_buf[in_pos];
      if (c == '\n') {
        ++in_pos;
        line.clear();
        break;
      }
      if (!is_token_space(c)) break;
      line += c;
      ++in_pos;
    }
  }
  bool any = !line.empty();
  for (;;) {
    if (in_pos == in_len && !in_fill()) break;
    any = true;
    const char* begin = in_buf + in_pos;
    const auto* nl = static_cast<const char*>(std::memchr(begin, '\n', in_len - in_pos));
    if (nl != nullptr) {
      line.append(begin, static_cast<std::size_t>(nl - begin));
      in_pos = static_cast<std::size_t>(nl - in_buf) + 1;
      if (!line.empty() && line.back() == '\r') line.pop_back();
      return line;
    }
    line.append(begin, in_len - in_pos);
    in_pos = in_len;
  }
  if (!any) fail(msg::eof);
  return line;
}

// exit(code)。出力を送り出して終わる。
[[noreturn]] inline void exit(i64 code) {
  flush();
  std::_Exit(static_cast<int>(code));
}

// assert。POTTO_CHECKED のときだけ検査する。
inline void assert_(bool ok) {
  if (checked && !ok) [[unlikely]]
    fail(msg::assert_failed);
}
inline void assert_(bool ok, const Str& m) {
  if (checked && !ok) [[unlikely]]
    fail(msg::assert_failed_with(m));
}
// 文言を作る関数を渡す形。Python の assert c, m と同じく、m は失敗したときだけ作る。
template <class F>
  requires std::is_invocable_r_v<Str, F&>
inline void assert_(bool ok, F&& make_msg) {
  if (checked && !ok) [[unlikely]]
    fail(msg::assert_failed_with(make_msg()));
}

}  // namespace pt

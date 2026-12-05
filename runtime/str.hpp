// SPDX-License-Identifier: CC0-1.0
// potto.hpp から読み込む部品で、単独では完結しない（ほかの部品を potto.hpp の順に前提とする）。
// str の操作。str はバイト列として扱う（添字と長さは1バイトずつ）。ord と chr だけは UTF-8 の1文字を扱う。
#pragma once
#include "core.hpp"

namespace pt {

// s[i]。負の添字は後ろから数える。範囲外は POTTO_CHECKED のときだけ検査する。
inline Str str_index(const Str& s, i64 i) {
  const i64 n = static_cast<i64>(s.size());
  const i64 j = i < 0 ? i + n : i;
  if (checked && (j < 0 || j >= n)) [[unlikely]]
    fail(msg::str_index_out_of_range(i, n));
  return Str(1, s[static_cast<std::size_t>(j)]);
}

// a[lo:hi:step] が選ぶ要素。k 番目（0 始まり）の位置は start + k * step で、count 個ある。
struct SliceRange {
  i64 start, step, count;
};

// CPython の PySlice_AdjustIndices と同じ。省いた端は nullopt。step が 0 なら（build でも）止まる。
// 端が極端でもあふれない（切り詰めた後の値だけで count を計算する）。
inline SliceRange slice_range(i64 len, std::optional<i64> lo, std::optional<i64> hi, std::optional<i64> step) {
  i64 st = step.value_or(1);
  if (st == 0) [[unlikely]]
    fail(msg::slice_step_zero);
  if (st < -std::numeric_limits<i64>::max()) st = -std::numeric_limits<i64>::max();  // -st があふれないように
  const bool down = st < 0;
  auto clamp = [&](std::optional<i64> x, i64 omitted) {
    if (!x) return omitted;
    i64 v = *x;
    if (v < 0) {
      v += len;  // v < 0 なので、あふれない
      if (v < 0) v = down ? -1 : 0;
    } else if (v >= len) {
      v = down ? len - 1 : len;
    }
    return v;
  };
  const i64 start = clamp(lo, down ? len - 1 : 0);
  const i64 stop = clamp(hi, down ? -1 : len);
  i64 count = 0;
  if (down) {
    if (stop < start) count = (start - stop - 1) / (-st) + 1;
  } else if (start < stop) {
    count = (stop - start - 1) / st + 1;
  }
  return {start, st, count};
}

// s[lo:hi:step]。step が 1 なら部分文字列を1回でコピーする。
inline Str str_slice(const Str& s, std::optional<i64> lo, std::optional<i64> hi, std::optional<i64> step) {
  const SliceRange r = slice_range(static_cast<i64>(s.size()), lo, hi, step);
  if (r.count == 0) return Str();
  if (r.step == 1) return s.substr(static_cast<std::size_t>(r.start), static_cast<std::size_t>(r.count));
  Str out;
  out.reserve(static_cast<std::size_t>(r.count));
  i64 p = r.start;
  for (i64 k = 0; k < r.count; ++k) {
    out += s[static_cast<std::size_t>(p)];
    if (k + 1 < r.count) p += r.step;  // 最後の後には進めない（あふれうる）
  }
  return out;
}

// s * n。n <= 0 なら空。
inline Str str_repeat(const Str& s, i64 n) {
  if (n <= 0 || s.empty()) return Str();
  std::size_t total;
  if (__builtin_mul_overflow(s.size(), static_cast<u64>(n), &total)) throw std::length_error("str_repeat");
  Str r;
  r.reserve(total);
  for (i64 k = 0; k < n; ++k) r += s;
  return r;
}

// ord(s)。s は UTF-8 のちょうど1文字（Python で書ける代用対 U+D800〜U+DFFF も読む）。
inline i64 ord(const Str& s) {
  const std::size_t n = s.size();
  auto byte = [&](std::size_t k) { return static_cast<unsigned char>(s[k]); };
  auto cont = [&](std::size_t k) { return (byte(k) & 0xC0) == 0x80; };
  if (n == 1 && byte(0) < 0x80) return byte(0);
  if (n == 2 && byte(0) >= 0xC2 && byte(0) <= 0xDF && cont(1)) return ((byte(0) & 0x1F) << 6) | (byte(1) & 0x3F);
  if (n == 3 && byte(0) >= 0xE0 && byte(0) <= 0xEF && cont(1) && cont(2)) {
    const i64 cp = ((byte(0) & 0x0F) << 12) | ((byte(1) & 0x3F) << 6) | (byte(2) & 0x3F);
    if (cp >= 0x800) return cp;
  }
  if (n == 4 && byte(0) >= 0xF0 && byte(0) <= 0xF4 && cont(1) && cont(2) && cont(3)) {
    const i64 cp = (i64{byte(0) & 0x07} << 18) | ((byte(1) & 0x3F) << 12) | ((byte(2) & 0x3F) << 6) | (byte(3) & 0x3F);
    if (cp >= 0x10000 && cp <= 0x10FFFF) return cp;
  }
  fail(msg::ord_not_one_char);
}

// chr(i)。0 <= i <= 0x10FFFF の外は Python と同じく止まる。
inline Str chr(i64 i) {
  if (i < 0 || i > 0x10FFFF) [[unlikely]]
    fail(msg::chr_out_of_range(i));
  const auto c = static_cast<std::uint32_t>(i);
  Str s;
  if (c < 0x80) {
    s += static_cast<char>(c);
  } else if (c < 0x800) {
    s += static_cast<char>(0xC0 | (c >> 6));
    s += static_cast<char>(0x80 | (c & 0x3F));
  } else if (c < 0x10000) {
    s += static_cast<char>(0xE0 | (c >> 12));
    s += static_cast<char>(0x80 | ((c >> 6) & 0x3F));
    s += static_cast<char>(0x80 | (c & 0x3F));
  } else {
    s += static_cast<char>(0xF0 | (c >> 18));
    s += static_cast<char>(0x80 | ((c >> 12) & 0x3F));
    s += static_cast<char>(0x80 | ((c >> 6) & 0x3F));
    s += static_cast<char>(0x80 | (c & 0x3F));
  }
  return s;
}

// repr(s)。' を含み " を含まなければ " で囲み、それ以外は ' で囲む。
// \\、囲みの引用符、\n、\r、\t はエスケープし、ほかの制御文字は \xHH にする。ASCII 以外はそのまま。
inline Str repr_str(const Str& s) {
  const bool use_double = s.find('\'') != Str::npos && s.find('"') == Str::npos;
  const char quote = use_double ? '"' : '\'';
  Str out;
  out.reserve(s.size() + 2);
  out += quote;
  for (const char ch : s) {
    const auto c = static_cast<unsigned char>(ch);
    if (ch == quote || ch == '\\') {
      out += '\\';
      out += ch;
    } else if (ch == '\n') {
      out += "\\n";
    } else if (ch == '\r') {
      out += "\\r";
    } else if (ch == '\t') {
      out += "\\t";
    } else if (c < 0x20 || c == 0x7F) {
      static constexpr char hex[] = "0123456789abcdef";
      out += "\\x";
      out += hex[c >> 4];
      out += hex[c & 0xF];
    } else {
      out += ch;
    }
  }
  out += quote;
  return out;
}

// ---- 文字列のメソッド ----
// str はバイト列として扱う。空白は Python の str.split() と同じ ASCII の空白（' '、\t\n\v\f\r、\x1c〜\x1f）、
// 大文字・小文字・数字・英字は ASCII だけ（ASCII 以外のバイトはそのまま）。

namespace detail {
inline bool is_space(char c) {
  const auto u = static_cast<unsigned char>(c);
  return u == ' ' || (u >= 9 && u <= 13) || (u >= 0x1c && u <= 0x1f);
}
inline bool is_upper(char c) { return c >= 'A' && c <= 'Z'; }
inline bool is_lower(char c) { return c >= 'a' && c <= 'z'; }

// s の両端から pred を満たす文字を取り除く（left、right で端を選ぶ）。
template <class Pred>
Str strip_by(const Str& s, bool left, bool right, Pred pred) {
  std::size_t lo = 0, hi = s.size();
  if (left)
    while (lo < hi && pred(s[lo])) ++lo;
  if (right)
    while (hi > lo && pred(s[hi - 1])) --hi;
  return s.substr(lo, hi - lo);
}

// 詰め文字は、詰めるかどうかによらず、ちょうど1バイト。
inline char fill_byte(const Str& fill) {
  if (fill.size() != 1) [[unlikely]]
    fail(msg::fill_not_one_byte);
  return fill[0];
}

// s を width 以上の長さにする。左に left 個、右に right 個の詰め文字を足す。
inline Str padded(const Str& s, std::size_t left, std::size_t right, char fill) {
  Str r;
  r.reserve(s.size() + left + right);
  r.append(left, fill);
  r += s;
  r.append(right, fill);
  return r;
}

// width に足りない分（足りていれば 0）。
inline std::size_t shortfall(const Str& s, i64 width) {
  return width > static_cast<i64>(s.size()) ? static_cast<std::size_t>(width) - s.size() : 0;
}
}  // namespace detail

inline Str str_strip(const Str& s) { return detail::strip_by(s, true, true, detail::is_space); }
inline Str str_lstrip(const Str& s) { return detail::strip_by(s, true, false, detail::is_space); }
inline Str str_rstrip(const Str& s) { return detail::strip_by(s, false, true, detail::is_space); }
inline Str str_strip(const Str& s, const Str& chars) {
  return detail::strip_by(s, true, true, [&](char c) { return chars.find(c) != Str::npos; });
}
inline Str str_lstrip(const Str& s, const Str& chars) {
  return detail::strip_by(s, true, false, [&](char c) { return chars.find(c) != Str::npos; });
}
inline Str str_rstrip(const Str& s, const Str& chars) {
  return detail::strip_by(s, false, true, [&](char c) { return chars.find(c) != Str::npos; });
}

namespace detail {
// s[start:end] の窓（Python の ADJUST_INDICES：負の端は後ろから数え、0 と長さの間に切り詰める）。
// start が end より後なら空の窓ではなく、「窓がない」（nullopt）。count は 0、find は -1、startswith は偽になる。
inline std::optional<std::string_view> window(const Str& s, i64 start, i64 end) {
  const i64 n = static_cast<i64>(s.size());
  if (end > n) {
    end = n;
  } else if (end < 0) {
    end = std::max<i64>(end + n, 0);
  }
  if (start < 0) start = std::max<i64>(start + n, 0);
  if (start > end) return std::nullopt;
  return std::string_view(s).substr(static_cast<std::size_t>(start), static_cast<std::size_t>(end - start));
}
inline constexpr i64 to_end = std::numeric_limits<i64>::max();
}  // namespace detail

// s[start:end] の中の、重ならない一致の数。sub が空なら窓の長さ + 1。
inline i64 str_count(const Str& s, const Str& sub, i64 start = 0, i64 end = detail::to_end) {
  const auto w = detail::window(s, start, end);
  if (!w) return 0;
  if (sub.empty()) return static_cast<i64>(w->size()) + 1;
  i64 n = 0;
  for (std::size_t p = w->find(sub); p != std::string_view::npos; p = w->find(sub, p + sub.size())) ++n;
  return n;
}

// s[start:end] の中の最初（rfind は最後）の一致の位置（s の中での位置）。見つからなければ -1。
inline i64 str_find(const Str& s, const Str& sub, i64 start = 0, i64 end = detail::to_end) {
  const auto w = detail::window(s, start, end);
  if (!w) return -1;
  const std::size_t p = w->find(sub);
  return p == std::string_view::npos ? -1 : static_cast<i64>(p) + static_cast<i64>(w->data() - s.data());
}
inline i64 str_rfind(const Str& s, const Str& sub, i64 start = 0, i64 end = detail::to_end) {
  const auto w = detail::window(s, start, end);
  if (!w) return -1;
  const std::size_t p = w->rfind(sub);
  return p == std::string_view::npos ? -1 : static_cast<i64>(p) + static_cast<i64>(w->data() - s.data());
}
// s.index(sub)（str_index は s[i]）。find と同じだが、見つからなければ（build でも）止まる。
inline i64 str_index_of(const Str& s, const Str& sub, i64 start = 0, i64 end = detail::to_end) {
  const i64 p = str_find(s, sub, start, end);
  if (p < 0) [[unlikely]]
    fail(msg::str_not_found(repr_str(sub)));
  return p;
}

// 左から重ならない一致を count 回まで置き換える（count が負なら全部）。old が空なら、文字の間と両端に new を入れる。
inline Str str_replace(const Str& s, const Str& old, const Str& repl, i64 count = -1) {
  if (count < 0) count = std::numeric_limits<i64>::max();
  if (count == 0) return s;
  Str out;
  if (old.empty()) {
    i64 k = 0;
    for (std::size_t i = 0; i <= s.size(); ++i) {
      if (k < count) {
        out += repl;
        ++k;
      }
      if (i < s.size()) out += s[i];
    }
    return out;
  }
  std::size_t from = 0;
  i64 k = 0;
  for (std::size_t p = s.find(old); p != Str::npos && k < count; p = s.find(old, from), ++k) {
    out.append(s, from, p - from);
    out += repl;
    from = p + old.size();
  }
  if (k == 0) return s;
  out.append(s, from, Str::npos);
  return out;
}

inline bool str_startswith(const Str& s, const Str& p, i64 start = 0, i64 end = detail::to_end) {
  const auto w = detail::window(s, start, end);
  return w && w->starts_with(p);
}
inline bool str_endswith(const Str& s, const Str& p, i64 start = 0, i64 end = detail::to_end) {
  const auto w = detail::window(s, start, end);
  return w && w->ends_with(p);
}

inline Str str_upper(Str s) {
  for (char& c : s)
    if (detail::is_lower(c)) c = static_cast<char>(c - 'a' + 'A');
  return s;
}
inline Str str_lower(Str s) {
  for (char& c : s)
    if (detail::is_upper(c)) c = static_cast<char>(c - 'A' + 'a');
  return s;
}

inline bool str_isdigit(const Str& s) { return !s.empty() && std::all_of(s.begin(), s.end(), detail::is_digit); }
inline bool str_isalpha(const Str& s) {
  return !s.empty() && std::all_of(s.begin(), s.end(), [](char c) { return detail::is_upper(c) || detail::is_lower(c); });
}
// 大文字（小文字）が1つ以上あり、小文字（大文字）がない。
inline bool str_isupper(const Str& s) {
  return std::any_of(s.begin(), s.end(), detail::is_upper) && std::none_of(s.begin(), s.end(), detail::is_lower);
}
inline bool str_islower(const Str& s) {
  return std::any_of(s.begin(), s.end(), detail::is_lower) && std::none_of(s.begin(), s.end(), detail::is_upper);
}

// 先頭の符号（+ か -）を残して、0 で width まで埋める。
inline Str str_zfill(const Str& s, i64 width) {
  const std::size_t pad = detail::shortfall(s, width);
  if (pad == 0) return s;
  const std::size_t sign = !s.empty() && (s[0] == '+' || s[0] == '-') ? 1 : 0;
  Str r;
  r.reserve(s.size() + pad);
  r.append(s, 0, sign);
  r.append(pad, '0');
  r.append(s, sign, Str::npos);
  return r;
}
inline Str str_ljust(const Str& s, i64 width, const Str& fill = " ") {
  const char c = detail::fill_byte(fill);
  return detail::padded(s, 0, detail::shortfall(s, width), c);
}
inline Str str_rjust(const Str& s, i64 width, const Str& fill = " ") {
  const char c = detail::fill_byte(fill);
  return detail::padded(s, detail::shortfall(s, width), 0, c);
}
// CPython と同じ配分：left = marg / 2 + (marg & width & 1)。
inline Str str_center(const Str& s, i64 width, const Str& fill = " ") {
  const char c = detail::fill_byte(fill);
  const std::size_t marg = detail::shortfall(s, width);
  const std::size_t left = marg / 2 + (marg & static_cast<std::size_t>(width) & 1);
  return detail::padded(s, left, marg - left, c);
}

// bin(i)。-0b101 のように、符号は 0b の前。i64 の最小値でも、符号なしの数で絶対値を作るのであふれない。
inline Str bin(i64 i) {
  u64 m = i < 0 ? u64{0} - static_cast<u64>(i) : static_cast<u64>(i);
  Str digits;
  do {
    digits += static_cast<char>('0' + (m & 1));
    m >>= 1;
  } while (m != 0);
  digits += "b0";
  if (i < 0) digits += '-';
  std::reverse(digits.begin(), digits.end());
  return digits;
}

}  // namespace pt

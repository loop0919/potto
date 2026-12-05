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

}  // namespace pt

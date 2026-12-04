// SPDX-License-Identifier: CC0-1.0
// int（64 ビット）の計算。値の意味は常に Python と同じにする。
// 桁あふれは POTTO_CHECKED のときだけ検査し、検査しないときは 2**64 を法として巻き戻る（未定義動作にしない）。
// 0 での割り算など、Python で例外になるものは、どちらのモードでも止まる。
#pragma once
#include "core.hpp"

namespace pt {

inline i64 add(i64 a, i64 b) {
  i64 r;
  if (__builtin_add_overflow(a, b, &r) && checked) [[unlikely]]
    detail::overflow();
  return r;
}

inline i64 sub(i64 a, i64 b) {
  i64 r;
  if (__builtin_sub_overflow(a, b, &r) && checked) [[unlikely]]
    detail::overflow();
  return r;
}

inline i64 mul(i64 a, i64 b) {
  i64 r;
  if (__builtin_mul_overflow(a, b, &r) && checked) [[unlikely]]
    detail::overflow();
  return r;
}

inline i64 neg(i64 a) { return sub(0, a); }

inline i64 iabs(i64 a) { return a < 0 ? neg(a) : a; }

// a // b。商は負の無限大の向きに切り捨てる。
inline i64 floordiv(i64 a, i64 b) {
  if (b == 0) [[unlikely]]
    detail::zero_div();
  if (b == -1) return neg(a);  // INT64_MIN / -1 は C++ では止まる（SIGFPE）ので割り算をしない
  i64 q = a / b;
  if (a % b != 0 && ((a < 0) != (b < 0))) --q;
  return q;
}

// a % b。結果の符号は b と同じ。
inline i64 mod(i64 a, i64 b) {
  if (b == 0) [[unlikely]]
    detail::zero_div();
  if (b == -1) return 0;  // INT64_MIN % -1 も Python では 0
  i64 r = a % b;
  if (r != 0 && ((r < 0) != (b < 0))) r += b;
  return r;
}

// base ** exp。exp が負なら Python では float になるので止まる。
inline i64 ipow(i64 base, i64 exp) {
  if (exp < 0) [[unlikely]]
    fail(msg::negative_int_pow);
  i64 result = 1;
  u64 e = static_cast<u64>(exp);
  // base を2乗するのは、まだ上のビットが残っているときだけにする。
  // そうすれば、2乗があふれるのは答えもあふれるときに限られる。
  for (;;) {
    if (e & 1) result = mul(result, base);
    e >>= 1;
    if (e == 0) break;
    base = mul(base, base);
  }
  return result;
}

namespace detail {
// a (0 <= a < m) の m を法とした逆元。なければ止まる。
inline u64 inverse_mod(u64 a, u64 m) {
  __int128 old_r = a, r = m, old_s = 1, s = 0;
  while (r != 0) {
    __int128 q = old_r / r;
    __int128 t = old_r - q * r;
    old_r = r;
    r = t;
    t = old_s - q * s;
    old_s = s;
    s = t;
  }
  if (old_r != 1) fail(msg::pow_no_inverse);
  __int128 inv = old_s % static_cast<__int128>(m);
  if (inv < 0) inv += m;
  return static_cast<u64>(inv);
}
}  // namespace detail

// pow(a, b, m)。Python 3.8 以降と同じく、b が負なら a の逆元を -b 乗する。
// 結果は m > 0 なら [0, m)、m < 0 なら (m, 0]。
inline i64 pow_mod(i64 a, i64 b, i64 m) {
  if (m == 0) [[unlikely]]
    detail::zero_div();
  const u64 um = m < 0 ? 0 - static_cast<u64>(m) : static_cast<u64>(m);  // |m|（2**63 まで）
  if (um == 1) return 0;
  __int128 ra = static_cast<__int128>(a) % um;
  if (ra < 0) ra += um;
  u64 base = static_cast<u64>(ra);
  u64 e;
  if (b < 0) {
    base = detail::inverse_mod(base, um);
    e = 0 - static_cast<u64>(b);
  } else {
    e = static_cast<u64>(b);
  }
  unsigned __int128 r = 1, x = base;
  while (e != 0) {
    if (e & 1) r = r * x % um;
    x = x * x % um;
    e >>= 1;
  }
  const u64 res = static_cast<u64>(r);
  if (m < 0 && res != 0) return static_cast<i64>(res - um);  // res - |m| は (m, 0) に入る
  return static_cast<i64>(res);
}

// a << n。Python では a * 2**n。
inline i64 lshift(i64 a, i64 n) {
  if (n < 0) [[unlikely]]
    fail(msg::negative_shift);
  if (a == 0) return 0;
  if (n >= 64) {
    if constexpr (checked) detail::overflow();
    return 0;
  }
  const i64 r = static_cast<i64>(static_cast<u64>(a) << n);
  if (checked && (r >> n) != a) [[unlikely]]
    detail::overflow();
  return r;
}

// a >> n。Python では a // 2**n。
inline i64 rshift(i64 a, i64 n) {
  if (n < 0) [[unlikely]]
    fail(msg::negative_shift);
  if (n >= 64) return a < 0 ? -1 : 0;
  return a >> n;
}

// range の step が 0 なら止まる（Python の ValueError）。
inline void check_range_step(i64 step) {
  if (step == 0) [[unlikely]]
    fail(msg::range_step_zero);
}

namespace detail {
enum class ParseInt { ok, bad, overflow };

// int() が前後に許す空白（Python の int() と同じ6文字）。
inline bool is_strip_space(char c) {
  return c == ' ' || c == '\t' || c == '\n' || c == '\v' || c == '\f' || c == '\r';
}

inline int digit_value(char c) {
  if (c >= '0' && c <= '9') return c - '0';
  if (c >= 'a' && c <= 'z') return c - 'a' + 10;
  if (c >= 'A' && c <= 'Z') return c - 'A' + 10;
  return 99;
}

// Python の int(s, base) と同じ書き方を読む。base は 0 か 2〜36。
// 前後の空白、符号、基数に合った 0x・0o・0b、数字の間の1つずつの _ を受け付ける。
// overflow のときも、out には 2**64 を法とした値を入れる。
inline ParseInt parse_int(std::string_view s, i64 base, i64& out) {
  std::size_t i = 0, n = s.size();
  while (i < n && is_strip_space(s[i])) ++i;
  while (n > i && is_strip_space(s[n - 1])) --n;
  bool negative = false;
  if (i < n && (s[i] == '+' || s[i] == '-')) {
    negative = s[i] == '-';
    ++i;
  }
  bool prefixed = false;
  if (n - i >= 2 && s[i] == '0') {
    const char p = static_cast<char>(s[i + 1] | 0x20);
    const i64 prefix_base = p == 'x' ? 16 : p == 'o' ? 8 : p == 'b' ? 2 : 0;
    if (prefix_base != 0 && (base == 0 || base == prefix_base)) {
      base = prefix_base;
      i += 2;
      prefixed = true;
    }
  }
  // 基数 0 で接頭辞がなければ10進。ただし 0 以外の数を 0 で始めてはいけない。
  const bool no_leading_zero = base == 0;
  if (base == 0) base = 10;
  const std::size_t start = i;
  u64 acc = 0;
  bool wrapped = false;
  bool underscore_ok = prefixed;  // 接頭辞の直後だけは _ で始めてよい
  bool last_underscore = false;
  bool any_digit = false;
  bool all_zero = true;
  for (; i < n; ++i) {
    const char c = s[i];
    if (c == '_') {
      if (!underscore_ok) return ParseInt::bad;
      underscore_ok = false;
      last_underscore = true;
      continue;
    }
    const int d = digit_value(c);
    if (d >= base) return ParseInt::bad;
    any_digit = true;
    underscore_ok = true;
    last_underscore = false;
    if (d != 0) all_zero = false;
    u64 next;
    if (__builtin_mul_overflow(acc, static_cast<u64>(base), &next)) wrapped = true;
    if (__builtin_add_overflow(next, static_cast<u64>(d), &acc)) wrapped = true;
  }
  if (!any_digit || last_underscore) return ParseInt::bad;
  if (no_leading_zero && s[start] == '0' && !all_zero) return ParseInt::bad;
  const u64 limit = negative ? u64{1} << 63 : (u64{1} << 63) - 1;
  out = static_cast<i64>(negative ? 0 - acc : acc);
  return wrapped || acc > limit ? ParseInt::overflow : ParseInt::ok;
}
}  // namespace detail

// int(s, base)。読めなければ止まる（文言には渡された s をそのまま入れる）。
inline i64 int_from_str(std::string_view s, i64 base = 10) {
  if (base != 0 && (base < 2 || base > 36)) [[unlikely]]
    fail(msg::bad_int_base(base));
  i64 v = 0;
  switch (detail::parse_int(s, base, v)) {
    case detail::ParseInt::ok:
      break;
    case detail::ParseInt::bad:
      fail(msg::bad_int(s));
    case detail::ParseInt::overflow:
      if constexpr (checked) detail::overflow();
      break;
  }
  return v;
}

// int(x)。0 の向きに切り捨てる。無限大と NaN は Python と同じく止まる。
inline i64 int_from_float(f64 x) {
  if (std::isnan(x)) [[unlikely]]
    fail(msg::float_to_int("nan"));
  if (std::isinf(x)) [[unlikely]]
    fail(msg::float_to_int(x > 0 ? "inf" : "-inf"));
  if (x >= -0x1p63 && x < 0x1p63) [[likely]]
    return static_cast<i64>(x);
  if constexpr (checked) detail::overflow();
  // |x| >= 2**63 の double は 2**11 の倍数の整数なので、次の計算はどれも誤差なく行える。
  f64 r = std::fmod(x, 0x1p64);
  if (r < 0) r += 0x1p64;
  return static_cast<i64>(static_cast<u64>(r));
}

}  // namespace pt

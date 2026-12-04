// SPDX-License-Identifier: CC0-1.0
// potto.hpp から読み込む部品で、単独では完結しない（ほかの部品を potto.hpp の順に前提とする）。
// float（double）の計算と表示。CPython の floatobject.c の振る舞いをなぞる。
// 0 での割り算、負の数の小数乗、累乗のあふれは、Python では例外なので、どちらのモードでも止まる。
#pragma once
#include "int.hpp"

namespace pt {

// a / b（float）。
inline f64 truediv(f64 a, f64 b) {
  if (b == 0.0) [[unlikely]]
    detail::zero_div();
  return a / b;
}

// a / b（int / int）。Python と同じく、正確な商を1回だけ丸める。
// 両方を double にしてから割ると、|a| や |b| が 2**53 を超えるとき丸めが2回になって値がずれる。
inline f64 truediv(i64 a, i64 b) {
  if (b == 0) [[unlikely]]
    detail::zero_div();
  constexpr i64 exact = i64{1} << 53;
  if (a >= -exact && a <= exact && b >= -exact && b <= exact) return static_cast<f64>(a) / static_cast<f64>(b);
  const bool negative = (a < 0) != (b < 0);
  const u64 ua = a < 0 ? 0 - static_cast<u64>(a) : static_cast<u64>(a);
  const u64 ub = b < 0 ? 0 - static_cast<u64>(b) : static_cast<u64>(b);  // b != 0 なので ub > 0
  // 0 / b は 0.0 で、符号は b の符号（Python で 0 / -10**18 は -0.0）。
  // ここで返さないと、下で __builtin_clzll(0)（未定義動作）を呼んでしまう。
  if (ua == 0) return negative ? -0.0 : 0.0;
  const int la = 64 - __builtin_clzll(ua);
  const int lb = 64 - __builtin_clzll(ub);
  // 商の整数部分が 55 ビット以上（64 ビット未満）になるように、割られる数をずらす。
  const int shift = std::max(0, 56 + lb - la);
  const unsigned __int128 num = static_cast<unsigned __int128>(ua) << shift;
  const u64 q = static_cast<u64>(num / ub);
  const bool sticky = num % ub != 0;
  // q（と sticky）を 53 ビットに、偶数への丸めで丸める。
  const int drop = (64 - __builtin_clzll(q)) - 53;
  u64 mant = q >> drop;
  const u64 rest = q & ((u64{1} << drop) - 1);
  const u64 half = u64{1} << (drop - 1);
  if (rest > half || (rest == half && (sticky || (mant & 1)))) ++mant;
  const f64 r = std::ldexp(static_cast<f64>(mant), drop - shift);
  return negative ? -r : r;
}

inline f64 truediv(i64 a, f64 b) { return truediv(static_cast<f64>(a), b); }
inline f64 truediv(f64 a, i64 b) { return truediv(a, static_cast<f64>(b)); }

namespace detail {
// CPython の _float_div_mod。
inline void float_div_mod(f64 vx, f64 wx, f64& floordiv, f64& mod) {
  if (wx == 0.0) [[unlikely]]
    zero_div();
  mod = std::fmod(vx, wx);
  f64 div = (vx - mod) / wx;
  if (mod != 0.0) {
    if ((wx < 0) != (mod < 0)) {
      mod += wx;
      div -= 1.0;
    }
  } else {
    mod = std::copysign(0.0, wx);
  }
  if (div != 0.0) {
    floordiv = std::floor(div);
    if (div - floordiv > 0.5) floordiv += 1.0;
  } else {
    floordiv = std::copysign(0.0, vx / wx);
  }
}

inline bool is_odd_integer(f64 x) { return std::fmod(std::fabs(x), 2.0) == 1.0; }
}  // namespace detail

// a // b（float）。
inline f64 ffloordiv(f64 a, f64 b) {
  f64 q, r;
  detail::float_div_mod(a, b, q, r);
  return q;
}

// a % b（float）。結果の符号は b と同じ。CPython の float_rem。
inline f64 fmod_py(f64 a, f64 b) {
  if (b == 0.0) [[unlikely]]
    detail::zero_div();
  f64 mod = std::fmod(a, b);
  if (mod != 0.0) {
    if ((b < 0) != (mod < 0)) mod += b;
  } else {
    mod = std::copysign(0.0, b);
  }
  return mod;
}

// a ** b（float）。CPython の float_pow。
inline f64 fpow(f64 iv, f64 iw) {
  if (iw == 0.0) return 1.0;
  if (std::isnan(iv)) return iv;
  if (std::isnan(iw)) return iv == 1.0 ? 1.0 : iw;
  if (std::isinf(iw)) {
    iv = std::fabs(iv);
    if (iv == 1.0) return 1.0;
    if ((iw > 0.0) == (iv > 1.0)) return std::fabs(iw);
    return 0.0;
  }
  if (std::isinf(iv)) {
    const bool odd = detail::is_odd_integer(iw);
    if (iw > 0.0) return odd ? iv : std::fabs(iv);
    return odd ? std::copysign(0.0, iv) : 0.0;
  }
  if (iv == 0.0) {
    if (iw < 0.0) detail::zero_div();  // Python の ZeroDivisionError
    return detail::is_odd_integer(iw) ? iv : 0.0;
  }
  bool negate = false;
  if (iv < 0.0) {
    if (iw != std::floor(iw)) fail(msg::negative_float_pow);  // Python では複素数になる
    iv = -iv;
    negate = detail::is_odd_integer(iw);
  }
  if (iv == 1.0) return negate ? -1.0 : 1.0;
  const f64 ix = std::pow(iv, iw);
  if (std::isinf(ix)) fail(msg::float_overflow);  // Python の OverflowError
  return negate ? -ix : ix;
}

// repr(x)。Python と同じく、最短で元の値に戻る数字の並びを使い、
// 10 進の指数 e が e < -4 か e >= 16 なら指数の形、そうでなければ小数点の形にする。
inline Str repr_float(f64 x) {
  if (std::isnan(x)) return "nan";
  if (std::isinf(x)) return x > 0 ? "inf" : "-inf";
  char buf[64];
  const auto res = std::to_chars(buf, buf + sizeof buf, x, std::chars_format::scientific);
  // buf は [-]D[.DDD]e(+|-)XX[X] の形。
  const char* p = buf;
  Str out;
  if (*p == '-') {
    out += '-';
    ++p;
  }
  char digits[32];
  int nd = 0;
  for (; *p != 'e'; ++p)
    if (*p != '.') digits[nd++] = *p;
  ++p;
  const bool exp_negative = *p == '-';
  ++p;
  int e = 0;
  for (; p < res.ptr; ++p) e = e * 10 + (*p - '0');
  if (exp_negative) e = -e;
  if (e < -4 || e >= 16) {
    out += digits[0];
    if (nd > 1) {
      out += '.';
      out.append(digits + 1, nd - 1);
    }
    out += e < 0 ? "e-" : "e+";
    const int ae = e < 0 ? -e : e;
    if (ae < 10) out += '0';
    out += std::to_string(ae);
  } else if (e < 0) {
    out += "0.";
    out.append(-e - 1, '0');
    out.append(digits, nd);
  } else if (nd <= e + 1) {
    out.append(digits, nd);
    out.append(e + 1 - nd, '0');
    out += ".0";
  } else {
    out.append(digits, e + 1);
    out += '.';
    out.append(digits + e + 1, nd - e - 1);
  }
  return out;
}

namespace detail {
inline bool is_digit(char c) { return c >= '0' && c <= '9'; }

inline bool equals_ignoring_case(std::string_view a, std::string_view lower) {
  if (a.size() != lower.size()) return false;
  for (std::size_t k = 0; k < a.size(); ++k) {
    const char c = a[k] >= 'A' && a[k] <= 'Z' ? static_cast<char>(a[k] + ('a' - 'A')) : a[k];
    if (c != lower[k]) return false;
  }
  return true;
}

// Python の float(s) と同じ書き方を読む。前後の空白、符号、inf・infinity・nan（大文字小文字は問わない）、
// 数字の間の1つずつの _、小数点、指数を受け付ける。16 進や nan(...) は受け付けない。
inline bool parse_float(std::string_view s, f64& out) {
  std::size_t i = 0, n = s.size();
  while (i < n && is_strip_space(s[i])) ++i;
  while (n > i && is_strip_space(s[n - 1])) --n;
  bool negative = false;
  if (i < n && (s[i] == '+' || s[i] == '-')) {
    negative = s[i] == '-';
    ++i;
  }
  const std::string_view word = s.substr(i, n - i);
  if (equals_ignoring_case(word, "inf") || equals_ignoring_case(word, "infinity")) {
    out = negative ? -HUGE_VAL : HUGE_VAL;
    return true;
  }
  if (equals_ignoring_case(word, "nan")) {
    const f64 nan = std::numeric_limits<f64>::quiet_NaN();
    out = negative ? -nan : nan;
    return true;
  }
  Str buf;  // _ を除いた、strtod に渡す文字列
  buf.reserve(n - i + 1);
  if (negative) buf += '-';
  // 数字の並び（間に1つずつ _ を挟んでよい）。0：数字がない、1：読めた、-1：_ の後に数字がない。
  auto digitpart = [&]() -> int {
    if (i >= n || !is_digit(s[i])) return 0;
    for (;;) {
      buf += s[i++];
      if (i < n && is_digit(s[i])) continue;
      if (i < n && s[i] == '_') {
        if (i + 1 < n && is_digit(s[i + 1])) {
          ++i;
          continue;
        }
        return -1;
      }
      return 1;
    }
  };
  const int int_part = digitpart();
  if (int_part < 0) return false;
  if (i < n && s[i] == '.') {
    buf += '.';
    ++i;
    const int frac_part = digitpart();
    if (frac_part < 0 || (int_part == 0 && frac_part == 0)) return false;
  } else if (int_part == 0) {
    return false;
  }
  if (i < n && (s[i] == 'e' || s[i] == 'E')) {
    buf += 'e';
    ++i;
    if (i < n && (s[i] == '+' || s[i] == '-')) buf += s[i++];
    if (digitpart() != 1) return false;
  }
  if (i != n) return false;
  out = std::strtod(buf.c_str(), nullptr);  // 正しく丸める。範囲外は inf か 0 になる（Python と同じ）
  return true;
}
}  // namespace detail

// float(s)。読めなければ止まる（文言には渡された s をそのまま入れる）。
inline f64 float_from_str(std::string_view s) {
  f64 v = 0;
  if (!detail::parse_float(s, v)) [[unlikely]]
    fail(msg::bad_float(s));
  return v;
}

// int と float の比較。Python と同じく、double に丸めずに正確に比べる。
// cmp_if(a, b) は a < b なら -1、a == b なら 0、a > b なら 1、b が NaN なら 2（比べられない）。
// NaN との比較は != だけが true になる。_if は (int, float)、_fi は (float, int) の順。
inline int cmp_if(i64 a, f64 b) {
  if (std::isnan(b)) return 2;
  if (b >= 0x1p63) return -1;
  if (b < -0x1p63) return 1;
  const f64 t = std::trunc(b);
  const i64 bi = static_cast<i64>(t);  // b は [-2**63, 2**63) にあるので正確
  if (a < bi) return -1;
  if (a > bi) return 1;
  const f64 frac = b - t;
  if (frac > 0) return -1;
  if (frac < 0) return 1;
  return 0;
}
inline bool eq_if(i64 a, f64 b) { return cmp_if(a, b) == 0; }
inline bool ne_if(i64 a, f64 b) { return cmp_if(a, b) != 0; }
inline bool lt_if(i64 a, f64 b) { return cmp_if(a, b) == -1; }
inline bool le_if(i64 a, f64 b) { const int c = cmp_if(a, b); return c == -1 || c == 0; }
inline bool gt_if(i64 a, f64 b) { return cmp_if(a, b) == 1; }
inline bool ge_if(i64 a, f64 b) { const int c = cmp_if(a, b); return c == 1 || c == 0; }
inline bool eq_fi(f64 a, i64 b) { return eq_if(b, a); }
inline bool ne_fi(f64 a, i64 b) { return ne_if(b, a); }
inline bool lt_fi(f64 a, i64 b) { return gt_if(b, a); }
inline bool le_fi(f64 a, i64 b) { return ge_if(b, a); }
inline bool gt_fi(f64 a, i64 b) { return lt_if(b, a); }
inline bool ge_fi(f64 a, i64 b) { return le_if(b, a); }

}  // namespace pt

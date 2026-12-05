// SPDX-License-Identifier: CC0-1.0
// potto.hpp から読み込む部品で、単独では完結しない（ほかの部品を potto.hpp の順に前提とする）。
// f 文字列の書式指定（Python の format(x, spec)）。型に合わない書式は、型検査が除く（src/sema/format.rs）。
// 数の並べ方は CPython の Python/formatter_unicode.c（calc_number_widths・fill_number）と同じにする。
// str の幅と精度はバイトで数える（str をバイト列とする）。
#pragma once
#include "float.hpp"
#include "print.hpp"
#include "str.hpp"

namespace pt {

// 書式指定。ないものは 0（文字）か -1（幅と精度）。fill は詰め文字で、書いていなければ ' '、詰め文字を
// 書かずに幅の前に 0 を書いたら '0'。zero は幅の前の 0（整列を書いていなければ、数は '=' で並べる）。
struct Spec {
  char fill, align, sign;
  bool alt, zero;
  i64 width;
  char grouping;
  i64 precision;
  char type;
};

namespace detail {

// digits（数字の並び）を右から group 桁ごとに sep で区切る。sep が 0 なら区切らない。区切りを含めた長さが
// min_width に届くまで左を 0 で埋め、埋めた 0 も区切る。区切りでは始めないので、min_width を1つ越えることが
// ある（CPython の _PyUnicode_InsertThousandsGrouping と同じ）。
inline Str group_digits(std::string_view digits, i64 min_width, char sep, i64 group) {
  Str out;  // 右から作り、最後に反転する
  i64 remaining = static_cast<i64>(digits.size());
  min_width = std::max<i64>(min_width, 0);
  bool use_sep = false;
  // 右から len 文字（数字が足りなければ 0）を置く。前に置いたものとの間に区切りを入れる。
  const auto put = [&](i64 len) {
    const i64 n_chars = std::min(remaining, len);
    if (use_sep) out += sep;
    for (i64 i = 0; i < n_chars; ++i) out += digits[static_cast<std::size_t>(--remaining)];
    out.append(static_cast<std::size_t>(len - n_chars), '0');
    use_sep = true;
  };
  if (sep != 0) {
    for (;;) {
      const i64 len = std::min(group, std::max({remaining, min_width, i64{1}}));
      put(len);
      min_width -= len;
      if (remaining <= 0 && min_width <= 0) break;
      min_width -= 1;  // 区切りの1文字
    }
  } else {
    put(std::max({remaining, min_width, i64{1}}));
  }
  std::reverse(out.begin(), out.end());
  return out;
}

// 符号（0 ならなし）、0x などの prefix、数字の並び digits、残り rest（小数点から後・指数・%・inf など）を、幅と
// 整列に合わせて並べる。group は区切りの桁数。
inline Str layout_number(const Spec& s, char sign, std::string_view prefix, std::string_view digits,
                         std::string_view rest, i64 group) {
  const char align = s.align != 0 ? s.align : (s.zero ? '=' : '>');
  const i64 fixed = i64{sign != 0} + static_cast<i64>(prefix.size() + rest.size());
  // 0 を '=' で詰めるときは、詰める 0 を数字の並びに入れて区切る（1234 を "010," で 00,001,234）。
  const i64 min_width = s.fill == '0' && align == '=' ? s.width - fixed : 0;
  // inf と nan には数字がない。詰め文字は、下の pad で入れる。
  const Str grouped = digits.empty() ? Str() : group_digits(digits, min_width, s.grouping, group);
  const i64 n = fixed + static_cast<i64>(grouped.size());
  const i64 pad = std::max<i64>(s.width - n, 0);
  i64 left = 0, mid = 0;
  switch (align) {
    case '<':
      break;
    case '^':
      left = pad / 2;
      break;
    case '=':
      mid = pad;
      break;
    default:
      left = pad;
      break;
  }
  Str out;
  out.reserve(static_cast<std::size_t>(n + pad));
  out.append(static_cast<std::size_t>(left), s.fill);
  if (sign != 0) out += sign;
  out += prefix;
  out.append(static_cast<std::size_t>(mid), s.fill);
  out += grouped;
  out += rest;
  out.append(static_cast<std::size_t>(pad - left - mid), s.fill);
  return out;
}

// 符号の文字。負なら '-'、そうでなければ '+' か ' ' の指定（なければ 0）。
inline char sign_char(bool negative, char sign) {
  if (negative) return '-';
  return sign == '+' || sign == ' ' ? sign : 0;
}

// x を printf の %.*e・%.*f・%.*g と同じに書く（std::to_chars は、正確な2進の値を偶数丸めする。Python と同じ）。
inline Str to_chars_str(f64 x, std::chars_format fmt, i64 precision) {
  // 小数点の前は 309 桁まで、指数は "e+308" の5文字まで。
  Str buf(static_cast<std::size_t>(precision) + 330, '\0');
  const auto r = std::to_chars(buf.data(), buf.data() + buf.size(), x, fmt, static_cast<int>(precision));
  buf.resize(static_cast<std::size_t>(r.ptr - buf.data()));
  return buf;
}

// "1.5e+08" の指数。
inline i64 exponent_of(std::string_view s) {
  const std::size_t e = s.find('e');
  i64 v = 0;
  for (std::size_t i = e + 2; i < s.size(); ++i) v = v * 10 + (s[i] - '0');
  return s[e + 1] == '-' ? -v : v;
}

// 数字の並びの後（指数の前、なければ終わり）に小数点がなければ入れる（`#` の書式）。
inline void ensure_point(Str& s) {
  if (s.find('.') != Str::npos) return;
  const std::size_t e = s.find('e');
  s.insert(e == Str::npos ? s.size() : e, 1, '.');
}

// 0 以上か nan の x を、型 s.type と精度で書いた文字列（符号なし）。
inline Str float_body(f64 x, const Spec& s) {
  const char t = s.type;
  if (t == 0) {
    // 型がなければ repr と同じ桁（精度は型検査が除く）。`#` なら指数の形でも小数点を書く（1.e+16）。
    Str r = repr_float(x);
    if (s.alt && std::isfinite(x)) ensure_point(r);
    return r;
  }
  const f64 v = t == '%' ? x * 100 : x;
  Str r;
  if (std::isnan(v)) {
    r = "nan";
  } else if (std::isinf(v)) {
    r = "inf";
  } else if (t == 'f' || t == 'F' || t == '%') {
    const i64 p = s.precision < 0 ? 6 : s.precision;
    r = to_chars_str(v, std::chars_format::fixed, p);
    if (s.alt) ensure_point(r);
  } else if (t == 'e' || t == 'E') {
    const i64 p = s.precision < 0 ? 6 : s.precision;
    r = to_chars_str(v, std::chars_format::scientific, p);
    if (s.alt) ensure_point(r);
  } else {
    // 'g' と 'G'。精度 0 は 1 とみなす。
    const i64 p = s.precision < 0 ? 6 : std::max<i64>(s.precision, 1);
    if (!s.alt) {
      // 末尾の 0 を消すので、double の正確な10進の桁（767 桁まで）を越える精度は 1100 にしても同じ。
      r = to_chars_str(v, std::chars_format::general, std::min<i64>(p, 1100));
    } else {
      // `#`：末尾の 0 を残し、小数点をいつも書く（printf の %#g と同じ）。p 桁に丸めたときの指数 x10 で形を選ぶ。
      r = to_chars_str(v, std::chars_format::scientific, p - 1);
      const i64 x10 = exponent_of(r);
      if (-4 <= x10 && x10 < p) r = to_chars_str(v, std::chars_format::fixed, p - 1 - x10);
      ensure_point(r);
    }
  }
  if (t == 'E' || t == 'F' || t == 'G') r = str_upper(std::move(r));
  if (t == '%') r += '%';
  return r;
}

}  // namespace detail

// format(x, spec)。nan の符号は書かない（Python と同じ。-nan も "+" の指定で +nan）。-0.0 は "-0.0"。
inline Str format(f64 x, const Spec& s) {
  const bool negative = std::signbit(x) && !std::isnan(x);
  const Str body = detail::float_body(std::fabs(x), s);
  std::size_t k = 0;
  while (k < body.size() && body[k] >= '0' && body[k] <= '9') ++k;
  const std::string_view b = body;
  return detail::layout_number(s, detail::sign_char(negative, s.sign), "", b.substr(0, k), b.substr(k), 3);
}

// int の e・f・g・% は float にして書く（Python と同じく、最も近い double に偶数丸めする）。
inline Str format(i64 x, const Spec& s) {
  switch (s.type) {
    case 'e':
    case 'E':
    case 'f':
    case 'F':
    case 'g':
    case 'G':
    case '%':
      return pt::format(static_cast<f64>(x), s);
    default:
      break;
  }
  const int base = s.type == 'b' ? 2 : s.type == 'o' ? 8 : s.type == 'x' || s.type == 'X' ? 16 : 10;
  const u64 mag = x < 0 ? u64{0} - static_cast<u64>(x) : static_cast<u64>(x);
  char buf[72];
  const auto r = std::to_chars(buf, buf + sizeof buf, mag, base);
  Str digits(buf, r.ptr);
  std::string_view prefix;
  if (s.type == 'X') digits = str_upper(std::move(digits));
  if (s.alt && base != 10) prefix = base == 2 ? "0b" : base == 8 ? "0o" : s.type == 'X' ? "0X" : "0x";
  return detail::layout_number(s, detail::sign_char(x < 0, s.sign), prefix, digits, "", base == 10 ? 3 : 4);
}

// 精度は先頭から何バイトを使うか、幅は何バイトに詰めるか。'=' の整列と符号などは型検査が除く。
inline Str format(const Str& x, const Spec& s) {
  const std::size_t n =
      s.precision >= 0 ? std::min(x.size(), static_cast<std::size_t>(s.precision)) : x.size();
  const i64 pad = std::max<i64>(s.width - static_cast<i64>(n), 0);
  const char align = s.align != 0 ? s.align : '<';
  const i64 left = align == '>' ? pad : align == '^' ? pad / 2 : 0;
  Str out;
  out.reserve(n + static_cast<std::size_t>(pad));
  out.append(static_cast<std::size_t>(left), s.fill);
  out.append(x, 0, n);
  out.append(static_cast<std::size_t>(pad - left), s.fill);
  return out;
}

}  // namespace pt

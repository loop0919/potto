// SPDX-License-Identifier: CC0-1.0
// potto.hpp から読み込む部品で、単独では完結しない（ほかの部品を potto.hpp の順に前提とする）。
// str()・repr()・bool()・print()。表示は Python と同じ文字列にする。
#pragma once
#include "float.hpp"
#include "io.hpp"
#include "dict.hpp"
#include "iter.hpp"
#include "list.hpp"
#include "str.hpp"

namespace pt {

// str(x)。
inline Str to_str(i64 x) {
  char buf[24];
  const auto r = std::to_chars(buf, buf + sizeof buf, x);
  return Str(buf, r.ptr);
}
inline Str to_str(f64 x) { return repr_float(x); }
inline Str to_str(bool b) { return b ? "True" : "False"; }
inline Str to_str(const Str& s) { return s; }
inline Str to_str(const char* s) { return s; }  // 文字列リテラルが bool に変換されないように
inline Str to_str(None) { return "None"; }
template <class... T>
Str to_str(const std::tuple<T...>& t);
template <class T>
Str to_str(const List<T>& a);
template <class T>
Str to_str(const VTuple<T>& a);
template <class K, class V>
Str to_str(const Dict<K, V>& d);
template <class T>
Str to_str(const Set<T>& s);

// repr(x)。str だけ引用符をつけ、ほかは str(x) と同じ。宣言は list.hpp。
template <class T>
Str repr(const T& x) {
  if constexpr (std::is_convertible_v<const T&, std::string_view>) {
    return repr_str(Str(x));
  } else {
    return pt::to_str(x);
  }
}

// タプルの要素は repr で表示する。(1, 'a', 2.0)、要素が1つなら (1,)、空なら ()。
template <class... T>
Str to_str(const std::tuple<T...>& t) {
  Str s = "(";
  std::apply(
      [&s](const auto&... xs) {
        [[maybe_unused]] bool first = true;
        ((s += first ? "" : ", ", first = false, s += pt::repr(xs)), ...);
      },
      t);
  if constexpr (sizeof...(T) == 1) s += ',';
  s += ')';
  return s;
}

// [1, 'a']。要素は repr で表示する。
template <class T>
Str to_str(const List<T>& a) {
  Str s = "[";
  for (i64 i = 0; i < a.len(); ++i) {
    if (i != 0) s += ", ";
    s += pt::repr(a.get(i));
  }
  s += ']';
  return s;
}
// (1, 2)、要素が1つなら (1,)、空なら ()。
template <class T>
Str to_str(const VTuple<T>& a) {
  Str s = "(";
  for (i64 i = 0; i < a.len(); ++i) {
    if (i != 0) s += ", ";
    s += pt::repr(a.get(i));
  }
  if (a.len() == 1) s += ',';
  s += ')';
  return s;
}

// {'a': 1}、空なら {}。キーと値は repr で表示する。
template <class K, class V>
Str to_str(const Dict<K, V>& d) {
  Str s = "{";
  auto it = pt::dict_items(d);
  std::tuple<K, V> kv;
  bool first = true;
  while (it.next(kv)) {
    if (!first) s += ", ";
    first = false;
    s += pt::repr(std::get<0>(kv));
    s += ": ";
    s += pt::repr(std::get<1>(kv));
  }
  s += '}';
  return s;
}
// {1, 2}、空なら set()。
template <class T>
Str to_str(const Set<T>& st) {
  if (st.len() == 0) return "set()";
  Str s = "{";
  auto it = pt::iter(st);
  T x;
  bool first = true;
  while (it.next(x)) {
    if (!first) s += ", ";
    first = false;
    s += pt::repr(x);
  }
  s += '}';
  return s;
}

// bool(x)。
inline bool truthy(i64 x) { return x != 0; }
inline bool truthy(f64 x) { return x != 0.0; }  // NaN は True
inline bool truthy(bool b) { return b; }
inline bool truthy(const Str& s) { return !s.empty(); }
inline bool truthy(None) { return false; }
template <class... T>
bool truthy(const std::tuple<T...>&) {
  return sizeof...(T) != 0;
}

template <class T>
bool truthy(const List<T>& a) {
  return a.len() != 0;
}
template <class T>
bool truthy(const VTuple<T>& a) {
  return a.len() != 0;
}
template <class K, class V>
bool truthy(const Dict<K, V>& d) {
  return d.len() != 0;
}
template <class T>
bool truthy(const Set<T>& s) {
  return s.len() != 0;
}

// 宣言は iter.hpp（any・all が使う）。
template <class T>
bool detail::is_truthy(const T& x) {
  return pt::truthy(x);
}

namespace detail {
// 出力のバッファに str(x) を書く。
inline void put(i64 x) {
  char buf[24];
  const auto r = std::to_chars(buf, buf + sizeof buf, x);
  out_write(buf, static_cast<std::size_t>(r.ptr - buf));
}
inline void put(const Str& s) { out_write(s.data(), s.size()); }
inline void put(const char* s) { out_write(s, std::strlen(s)); }
inline void put(f64 x) { put(repr_float(x)); }
inline void put(bool b) { b ? out_write("True", 4) : out_write("False", 5); }
inline void put(None) { out_write("None", 4); }
template <class... T>
void put(const std::tuple<T...>& t) {
  put(pt::to_str(t));
}
template <class T>
void put(const List<T>& a) {
  put(pt::to_str(a));
}
template <class T>
void put(const VTuple<T>& a) {
  put(pt::to_str(a));
}
template <class K, class V>
void put(const Dict<K, V>& d) {
  put(pt::to_str(d));
}
template <class T>
void put(const Set<T>& s) {
  put(pt::to_str(s));
}
template <UserClass T>
void put(const T& x) {
  put(pt::to_str(x));
}
}  // namespace detail

// print(*args, sep=sep, end=end)。各引数は str() で表示する。
template <class... A>
void print(const Str& sep, const Str& end, const A&... args) {
  [[maybe_unused]] bool first = true;
  ((first ? void() : detail::put(sep), first = false, detail::put(args)), ...);
  detail::put(end);
}

}  // namespace pt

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

namespace detail {
// 型 T の値の repr が、利用者のクラスの repr（利用者の __repr__ も）を呼びうるか。呼ばない入れ物は、repr の途中で
// 同じ入れ物に戻ることがないので、repr の途中かどうかを覚えない（速さのため）。
template <class T>
struct ReachesUser : std::bool_constant<UserClass<T>> {};
template <class T>
struct ReachesUser<List<T>> : ReachesUser<T> {};
template <class T>
struct ReachesUser<VTuple<T>> : ReachesUser<T> {};
template <class T>
struct ReachesUser<Set<T>> : ReachesUser<T> {};
template <class K, class V>
struct ReachesUser<Dict<K, V>> : std::bool_constant<ReachesUser<K>::value || ReachesUser<V>::value> {};
template <class... T>
struct ReachesUser<std::tuple<T...>> : std::bool_constant<(ReachesUser<T>::value || ...)> {};

// 長さの決まったタプル（std::tuple）の中身が同一か。値でコピーするタプルには番号がないので、repr の途中のタプル
// （TupleReprGuard）を中身で見分ける：ハンドル（オブジェクト・リスト・辞書・集合・tuple[T, ...]）は同じものを
// 指すか、int・bool・str は値が同じか、float はビット列が同じか（NaN も自分と同一になる）。入れ子のタプルと値の
// 構造体（生成したコードの pt_same）は、要素とフィールドを同じ決まりで比べる。利用者のコードは呼ばない。
inline bool same_item(i64 a, i64 b) { return a == b; }
inline bool same_item(bool a, bool b) { return a == b; }
inline bool same_item(f64 a, f64 b) { return std::bit_cast<u64>(a) == std::bit_cast<u64>(b); }
inline bool same_item(const Str& a, const Str& b) { return a == b; }
inline bool same_item(None, None) { return true; }
template <class T>
bool same_item(const Obj<T>& a, const Obj<T>& b) {
  return a.same(b);
}
template <class T>
bool same_item(const List<T>& a, const List<T>& b) {
  return a.id() == b.id();
}
template <class T>
bool same_item(const VTuple<T>& a, const VTuple<T>& b) {
  return a.id() == b.id();
}
template <class K, class V>
bool same_item(const Dict<K, V>& a, const Dict<K, V>& b) {
  return a.id() == b.id();
}
template <class T>
bool same_item(const Set<T>& a, const Set<T>& b) {
  return a.table().id() == b.table().id();
}
template <class T>
  requires std::is_base_of_v<ValueObj, T>
bool same_item(const T& a, const T& b) {
  return pt_same(a, b);
}
template <class... T>
bool same_item(const std::tuple<T...>& a, const std::tuple<T...>& b) {
  return [&]<std::size_t... I>(std::index_sequence<I...>) {
    return (same_item(std::get<I>(a), std::get<I>(b)) && ...);
  }(std::index_sequence_for<T...>{});
}

// 型 Tup の、repr の途中のタプル（その repr が持つコピー）。
template <class Tup>
inline std::vector<const Tup*> tuple_repr_busy;

// 長さの決まったタプルの repr の間、そのタプルを repr の途中として覚える（ReprGuard のタプル版）。同じ型で中身が
// 同一（same_item）のタプルが repr の途中なら busy。型ごとに覚えるので、外側と内側のタプルは別に数える。
template <class Tup>
class TupleReprGuard {
 public:
  explicit TupleReprGuard(const Tup& t)
      : busy_(std::ranges::any_of(tuple_repr_busy<Tup>, [&t](const Tup* p) { return same_item(*p, t); })) {
    if (!busy_) tuple_repr_busy<Tup>.push_back(&t);
  }
  ~TupleReprGuard() {
    if (!busy_) tuple_repr_busy<Tup>.pop_back();
  }
  TupleReprGuard(const TupleReprGuard&) = delete;
  TupleReprGuard& operator=(const TupleReprGuard&) = delete;
  // 同じタプルの repr の途中か。
  bool busy() const noexcept { return busy_; }

 private:
  bool busy_;
};

template <class... T>
Str tuple_repr(const std::tuple<T...>& t) {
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
}  // namespace detail

// タプルの要素は repr で表示する。(1, 'a', 2.0)、要素が1つなら (1,)、空なら ()。要素の repr が利用者のクラスの
// repr を呼びうるタプルは、利用者のコードが動く前にコピーして持つ（参照のままだと、利用者のコードがリストの要素や
// フィールドのタプルを消しうる）。Python の Py_ReprEnter と同じく、repr の途中のタプル（中身が同一のもの）に
// 戻ったら (...) にする。空のタプルは、Python と同じく見ない（ReachesUser が false）。
template <class... T>
Str to_str(const std::tuple<T...>& t) {
  if constexpr (detail::ReachesUser<std::tuple<T...>>::value) {
    const std::tuple<T...> keep = t;
    detail::TupleReprGuard<std::tuple<T...>> guard(keep);
    if (guard.busy()) return "(...)";
    return detail::tuple_repr(keep);
  } else {
    return detail::tuple_repr(t);
  }
}

namespace detail {
// 要素の repr が利用者のクラスの repr を呼びうるリストは、要素をコピーしてから repr する（利用者のコードがリストを
// 変えると、要素の参照は消えうる）。Python と同じく、毎回いまの長さと比べる。
template <class T>
Str list_repr(const List<T>& a) {
  Str s = "[";
  for (i64 i = 0; i < a.len(); ++i) {
    if (i != 0) s += ", ";
    if constexpr (ReachesUser<T>::value) {
      const T x = a.get(i);
      s += pt::repr(x);
    } else {
      s += pt::repr(a.get(i));
    }
  }
  s += ']';
  return s;
}
// タプル（tuple[T, ...]）は作った後に変わらないので、repr の間に持つハンドルのコピー（to_str の keep）が要素を守る。
template <class T>
Str vtuple_repr(const VTuple<T>& a) {
  Str s = "(";
  for (i64 i = 0; i < a.len(); ++i) {
    if (i != 0) s += ", ";
    s += pt::repr(a.get(i));
  }
  if (a.len() == 1) s += ',';
  s += ')';
  return s;
}
// キーと値の repr が利用者のクラスの repr を呼びうる辞書は、Python の dict の repr と同じく、利用者の __repr__ が
// 辞書のキーを増減しても止めずに、入れた順の次の要素へ進む（Dict::entry_from。キーと値は取り出したコピー）。
template <class K, class V>
Str dict_repr(const Dict<K, V>& d) {
  if (d.len() == 0) return "{}";
  Str s = "{";
  bool first = true;
  if constexpr (ReachesUser<K>::value || ReachesUser<V>::value) {
    std::size_t pos = 0;
    K k{};
    V v{};
    while (d.entry_from(pos, k, v)) {
      if (!first) s += ", ";
      first = false;
      s += pt::repr(k);
      s += ": ";
      s += pt::repr(v);
    }
  } else {
    auto it = pt::dict_items(d);
    std::tuple<K, V> kv;
    while (it.next(kv)) {
      if (!first) s += ", ";
      first = false;
      s += pt::repr(std::get<0>(kv));
      s += ": ";
      s += pt::repr(std::get<1>(kv));
    }
  }
  s += '}';
  return s;
}
// 要素の repr が利用者のクラスの repr を呼びうる集合は、Python の set の repr と同じく、要素をすべて取り出してから
// repr する（利用者の __repr__ が集合を変えても、表示する要素は変わらない）。
template <class T>
Str set_repr(const Set<T>& st) {
  if (st.len() == 0) return "set()";
  Str s = "{";
  auto it = pt::iter(st);
  T x;
  bool first = true;
  if constexpr (ReachesUser<T>::value) {
    std::vector<T> xs;
    xs.reserve(static_cast<std::size_t>(st.len()));
    while (it.next(x)) xs.push_back(x);
    for (const T& y : xs) {
      if (!first) s += ", ";
      first = false;
      s += pt::repr(y);
    }
  } else {
    while (it.next(x)) {
      if (!first) s += ", ";
      first = false;
      s += pt::repr(x);
    }
  }
  s += '}';
  return s;
}
}  // namespace detail

// 要素の repr が利用者のクラスの repr を呼びうる入れ物（detail::ReachesUser）は、Python の Py_ReprEnter と同じく、
// repr の途中の同じ入れ物（同じ id）を [...]・(...)・{...}・set(...) にする（利用者の __repr__ が、自分を入れた
// モジュールの変数のリストを repr しても止まる）。Python と同じく、リストとタプルは空かどうかを先に、辞書と集合は
// 後に見る。repr の間は、入れ物のハンドルのコピーを持つ（利用者のコードが変数に別の入れ物を入れても消えない）。
// 要素も、利用者のコードが動く前にコピーを持つ（リストは list_repr、辞書と集合は取り出した値。利用者のコードが
// 入れ物を変えても、repr している要素は消えない）。
// 長さの決まったタプル（std::tuple）は値で番号がないので、中身で見分ける（上の to_str と TupleReprGuard）。

// [1, 'a']。要素は repr で表示する。
template <class T>
Str to_str(const List<T>& a) {
  if constexpr (detail::ReachesUser<T>::value) {
    if (a.len() == 0) return "[]";
    const List<T> keep = a;
    ReprGuard guard(keep.id());
    if (guard.busy()) return "[...]";
    return detail::list_repr(keep);
  } else {
    return detail::list_repr(a);
  }
}
// (1, 2)、要素が1つなら (1,)、空なら ()。
template <class T>
Str to_str(const VTuple<T>& a) {
  if constexpr (detail::ReachesUser<T>::value) {
    if (a.len() == 0) return "()";
    const VTuple<T> keep = a;
    ReprGuard guard(keep.id());
    if (guard.busy()) return "(...)";
    return detail::vtuple_repr(keep);
  } else {
    return detail::vtuple_repr(a);
  }
}

// {'a': 1}、空なら {}。キーと値は repr で表示する。
template <class K, class V>
Str to_str(const Dict<K, V>& d) {
  if constexpr (detail::ReachesUser<K>::value || detail::ReachesUser<V>::value) {
    const Dict<K, V> keep = d;
    ReprGuard guard(keep.id());
    if (guard.busy()) return "{...}";
    return detail::dict_repr(keep);
  } else {
    return detail::dict_repr(d);
  }
}
// {1, 2}、空なら set()。
template <class T>
Str to_str(const Set<T>& st) {
  if constexpr (detail::ReachesUser<T>::value) {
    const Set<T> keep = st;
    ReprGuard guard(keep.table().id());
    if (guard.busy()) return "set(...)";
    return detail::set_repr(keep);
  } else {
    return detail::set_repr(st);
  }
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

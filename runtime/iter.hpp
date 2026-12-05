// SPDX-License-Identifier: CC0-1.0
// potto.hpp から読み込む部品で、単独では完結しない（ほかの部品を potto.hpp の順に前提とする）。
// 繰り返しの部品（range・enumerate・zip・reversed・map・filter・ジェネレータ式）と、それを受け取る関数（list()・sorted()・
// sum() など）。
#pragma once
#include "dict.hpp"

namespace pt {

// 繰り返し：next(out) で次の要素を out に入れて true、なければ false を返すもの。要素の型は value_type。
// pt::iter(x)（リスト・可変長タプル・文字列・辞書・集合）、dict_values・dict_items と、このファイルの部品が返す。
// 受け取る関数は、コンテナを直接は受け取らない（生成するコードが pt::iter(x) を渡す）。
template <class It>
using iter_value_t = typename std::remove_cvref_t<It>::value_type;

template <class It>
concept Iterator = requires(std::remove_cvref_t<It>& it, iter_value_t<It>& x) {
  { it.next(x) } -> std::same_as<bool>;
};

namespace detail {
// bool(x)。定義は print.hpp。print.hpp より前のこの部品から使えるように、ここで宣言する。
template <class T>
bool is_truthy(const T& x);
}  // namespace detail

// ジェネレータ式（押す繰り返し）。fn(yield) が、要素を1つ作るごとに yield(x) を呼び、yield が false を返したら止める。
// 要素の型は T。生成するコードは、ジェネレータ式を作った式の中で使い終える（fn が参照で取り込んだ変数より長く生きない）。
template <class T, class Fn>
class Gen {
 public:
  using value_type = T;
  explicit Gen(Fn fn) : fn_(std::move(fn)) {}
  // 要素を1つずつ f に渡す。f が false を返したら止める。1回だけ呼ぶ。
  template <class F>
  void run(F& f) {
    fn_([&f](const T& x) -> bool { return f(x); });
  }

 private:
  Fn fn_;
};
template <class T, class Fn>
auto gen(Fn fn) {
  return Gen<T, Fn>(std::move(fn));
}

template <class G>
struct is_gen : std::false_type {};
template <class T, class Fn>
struct is_gen<Gen<T, Fn>> : std::true_type {};
template <class G>
concept Generator = is_gen<std::remove_cvref_t<G>>::value;

// 受け取る関数が受け取るもの：繰り返しか、ジェネレータ式。
template <class S>
concept Source = Iterator<S> || Generator<S>;

// src の要素を1つずつ f に渡す。f が false を返したら止める。下の受け取る関数は、すべてこれで要素を読む。
template <Iterator S, class F>
void for_each(S&& src, F&& f) {
  iter_value_t<S> x{};
  while (src.next(x))
    if (!f(std::as_const(x))) return;
}
template <Generator G, class F>
void for_each(G&& g, F&& f) {
  g.run(f);
}

// ---- 繰り返しの部品 ----

// range(start, stop, step)。inclusive なら stop も含む（`range(1, =n)`）。step が 0 なら止まる。
// 番号 k の要素は start + k * step で、u64 で巻き戻して計算する（値は i64 に収まる）。端の値でもあふれない。
class RangeIter {
 public:
  using value_type = i64;
  RangeIter(i64 start, i64 stop, i64 step, bool inclusive)
      : first_(start), step_(static_cast<u64>(step)), up_(step > 0) {
    check_range_step(step);
    const bool some = up_ ? (inclusive ? start <= stop : start < stop) : (inclusive ? start >= stop : start > stop);
    if (!some) {
      empty_ = done_ = true;
      return;
    }
    u64 dist = up_ ? static_cast<u64>(stop) - static_cast<u64>(start) : static_cast<u64>(start) - static_cast<u64>(stop);
    if (!inclusive) --dist;
    last_ = dist / abs_step();
  }
  bool next(i64& out) {
    if (done_) return false;
    out = at(k_);
    if (k_ == last_)
      done_ = true;
    else
      ++k_;
    return true;
  }
  // x in range(...)。要素を回さずに、範囲と step の倍数かどうかで決める（Python と同じ）。
  bool contains(i64 x) const {
    if (empty_ || (up_ ? x < first_ : x > first_)) return false;
    const u64 d = up_ ? static_cast<u64>(x) - static_cast<u64>(first_) : static_cast<u64>(first_) - static_cast<u64>(x);
    return d % abs_step() == 0 && d / abs_step() <= last_;
  }
  // 同じ要素を逆の順に出す range（回す前に使う）。
  RangeIter reversed() const {
    RangeIter r = *this;
    if (!empty_) {
      r.first_ = at(last_);
      r.step_ = 0 - step_;
      r.up_ = !up_;
    }
    return r;
  }

 private:
  i64 first_;
  u64 step_;
  bool up_;
  u64 last_ = 0;  // 最後の要素の番号
  u64 k_ = 0;     // 次に出す要素の番号
  bool empty_ = false;
  bool done_ = false;

  u64 abs_step() const { return up_ ? step_ : 0 - step_; }
  i64 at(u64 k) const { return static_cast<i64>(static_cast<u64>(first_) + k * step_); }
};

inline RangeIter range_iter(i64 start, i64 stop, i64 step, bool inclusive = false) {
  return RangeIter(start, stop, step, inclusive);
}
// reversed(range(start, stop, step))。
inline RangeIter reversed_range(i64 start, i64 stop, i64 step, bool inclusive = false) {
  return RangeIter(start, stop, step, inclusive).reversed();
}

// 決まった長さのタプル（要素の型はすべて T）を回す。
template <class T, std::size_t N>
class ArrayIter {
 public:
  using value_type = T;
  explicit ArrayIter(std::array<T, N> a) : a_(std::move(a)) {}
  bool next(T& out) {
    if (i_ == N) return false;
    out = a_[i_++];
    return true;
  }

 private:
  std::array<T, N> a_;
  std::size_t i_ = 0;
};
// 要素の型 T は呼ぶ側が書く（空のタプルの要素の型は、タプルの型からはわからないため）。
template <class T, class... U>
ArrayIter<T, sizeof...(U)> tuple_iter(const std::tuple<U...>& t) {
  static_assert((std::is_same_v<T, U> && ...), "タプルの要素の型がそろっていない");
  return ArrayIter<T, sizeof...(U)>(
      std::apply([](const U&... xs) { return std::array<T, sizeof...(U)>{xs...}; }, t));
}

// enumerate(it, start)。番号は要素を取り出してから数える。番号があふれるのは、その番号の要素を出すときだけ。
template <class It>
class EnumerateIter {
 public:
  using value_type = std::tuple<i64, iter_value_t<It>>;
  EnumerateIter(It it, i64 start) : it_(std::move(it)), n_(start) {}
  bool next(value_type& out) {
    if (!it_.next(std::get<1>(out))) return false;
    if (started_)
      n_ = pt::add(n_, 1);
    else
      started_ = true;
    std::get<0>(out) = n_;
    return true;
  }

 private:
  It it_;
  i64 n_;
  bool started_ = false;
};
template <Iterator It>
auto enumerate_iter(It&& it, i64 start) {
  return EnumerateIter<std::remove_cvref_t<It>>(std::forward<It>(it), start);
}

// zip(its...)。前の繰り返しから順に取り出し、どれかが終わったら、その後の繰り返しは進めずに終わる（Python と同じ）。
template <class... Its>
class ZipIter {
 public:
  using value_type = std::tuple<iter_value_t<Its>...>;
  explicit ZipIter(Its... its) : its_(std::move(its)...) {}
  bool next(value_type& out) { return next_each(out, std::index_sequence_for<Its...>()); }

 private:
  std::tuple<Its...> its_;

  template <std::size_t... I>
  bool next_each(value_type& out, std::index_sequence<I...>) {
    return (std::get<I>(its_).next(std::get<I>(out)) && ...);
  }
};
template <Iterator... Its>
auto zip_iter(Its&&... its) {
  return ZipIter<std::remove_cvref_t<Its>...>(std::forward<Its>(its)...);
}

// map(f, its...)。取り出すたびに、前の繰り返しから順に1つずつ取り出して f に渡す。どれかが終わったら、その後の
// 繰り返しは進めずに終わる（Python と同じ）。f は値で持つ（生成するコードは、繰り返しをその文の中で使い終える）。
template <class F, class... Its>
class MapIter {
 public:
  using value_type = std::decay_t<std::invoke_result_t<F&, iter_value_t<Its>&...>>;
  explicit MapIter(F f, Its... its) : f_(std::move(f)), its_(std::move(its)...) {}
  bool next(value_type& out) { return next_each(out, std::index_sequence_for<Its...>()); }

 private:
  F f_;
  std::tuple<Its...> its_;
  std::tuple<iter_value_t<Its>...> args_;

  template <std::size_t... I>
  bool next_each(value_type& out, std::index_sequence<I...>) {
    if (!(std::get<I>(its_).next(std::get<I>(args_)) && ...)) return false;
    out = f_(std::get<I>(args_)...);
    return true;
  }
};
template <class F, Iterator... Its>
auto map_iter(F&& f, Its&&... its) {
  return MapIter<std::decay_t<F>, std::remove_cvref_t<Its>...>(std::forward<F>(f), std::forward<Its>(its)...);
}

// filter(f, it)。f の値が真（bool(x) と同じ）の要素だけを出す。
template <class F, class It>
class FilterIter {
 public:
  using value_type = iter_value_t<It>;
  FilterIter(F f, It it) : f_(std::move(f)), it_(std::move(it)) {}
  bool next(value_type& out) {
    while (it_.next(out))
      if (detail::is_truthy(f_(std::as_const(out)))) return true;
    return false;
  }

 private:
  F f_;
  It it_;
};
template <class F, Iterator It>
auto filter_iter(F&& f, It&& it) {
  return FilterIter<std::decay_t<F>, std::remove_cvref_t<It>>(std::forward<F>(f), std::forward<It>(it));
}

// reversed(a)（リストと可変長タプル）。ハンドルのコピーを持ち、Python と同じく、毎回いまの長さを見ながら後ろから読む。
// 回している途中に足した要素は出さず、短くなって位置が範囲の外になれば終わる。
template <class T, class C>
class ReverseIndexIter {
 public:
  using value_type = T;
  explicit ReverseIndexIter(C c) : c_(std::move(c)), i_(c_.len() - 1) {}
  bool next(T& out) {
    if (i_ >= 0 && i_ < c_.len()) {
      out = c_.get(i_--);
      return true;
    }
    i_ = -1;
    return false;
  }

 private:
  C c_;
  i64 i_;
};
template <class T>
auto reversed(const List<T>& a) {
  return ReverseIndexIter<T, List<T>>(a);
}
template <class T>
auto reversed(const VTuple<T>& a) {
  return ReverseIndexIter<T, VTuple<T>>(a);
}

// reversed(s)。1バイトずつの Str。回している間に元の変数が変わっても影響しないよう、複製を持つ。
class ReverseStrIter {
 public:
  using value_type = Str;
  explicit ReverseStrIter(Str s) : s_(std::move(s)), i_(s_.size()) {}
  bool next(Str& out) {
    if (i_ == 0) return false;
    out.assign(1, s_[--i_]);
    return true;
  }

 private:
  Str s_;
  std::size_t i_;
};
inline ReverseStrIter reversed(const Str& s) { return ReverseStrIter(s); }

// ---- 繰り返しを受け取る関数 ----

// list(x)。
template <Source S>
List<iter_value_t<S>> to_list(S&& src) {
  List<iter_value_t<S>> r;
  for_each(src, [&r](const iter_value_t<S>& x) {
    r.append(x);
    return true;
  });
  return r;
}

// tuple(x)。リストからは list.hpp の to_vtuple（この関数はリストを受け取らない）。
template <Source S>
VTuple<iter_value_t<S>> to_vtuple(S&& src) {
  return detail::adopt_vtuple(to_list(src));
}

// set(x)。同じ要素は最初の位置に1つ。
template <Source S>
Set<iter_value_t<S>> to_set(S&& src) {
  Set<iter_value_t<S>> r;
  for_each(src, [&r](const iter_value_t<S>& x) {
    r.add(x);
    return true;
  });
  return r;
}

// dict(x)（要素は2要素のタプル）。同じキーは、最初の位置に後の値が入る。
template <Source S>
auto to_dict(S&& src) {
  using P = iter_value_t<S>;
  Dict<std::tuple_element_t<0, P>, std::tuple_element_t<1, P>> r;
  for_each(src, [&r](const P& kv) {
    r.set(std::get<0>(kv), std::get<1>(kv));
    return true;
  });
  return r;
}

// a.extend(x)（x はジェネレータ式）。要素を作るたびに足す（Python と同じく、作る式は足した後の a を読む）。
template <class T, Source S>
void extend(const List<T>& a, S&& src) {
  for_each(src, [&a](const T& x) {
    a.append(x);
    return true;
  });
}

// sorted(x, reverse=)。安定な並べ替えで、reverse は比べ方を逆にする（同じ値の順を保つ）。
template <Source S>
List<iter_value_t<S>> sorted(S&& src, bool reverse) {
  List<iter_value_t<S>> r = to_list(src);
  r.sort(reverse);
  return r;
}

// a.sort(key=, reverse=)。key は要素ごとに先頭から1回ずつ、並べる前に呼ぶ（list.hpp の List::sort_by）。a はハンドルの
// コピーで受け取る。key がほかのリストの要素だった a を動かしても（`g[0].sort(key=k)` の k が g を伸ばす）、a の
// 変数を別のリストにしても（`global b`）、並べるのは呼んだときのリスト。
template <class T, class F>
void sort_by(List<T> a, F key, bool reverse) {
  a.sort_by(key, reverse);
}

// sorted(x, key=, reverse=)。要素をすべて取り出してから、key を呼んで並べる（Python と同じ）。
template <Source S, class F>
List<iter_value_t<S>> sorted_by(S&& src, F key, bool reverse) {
  List<iter_value_t<S>> r = to_list(src);
  r.sort_by(key, reverse);
  return r;
}

// sum(x)（要素は int か bool）。run では桁あふれを検査する。
template <Source S>
i64 sum_int(S&& src) {
  i64 s = 0;
  for_each(src, [&s](const iter_value_t<S>& x) {
    s = pt::add(s, static_cast<i64>(x));
    return true;
  });
  return s;
}

// sum(x)（要素は float）。Python 3.12 からの sum と同じく、0 に最初の要素を足した後は、Neumaier の補正つきで足す。
// 補正は、有限で 0 でなければ最後に足す。空なら 0.0（Python は int の 0。型から結果の型を決めるため）。
template <Source S>
f64 sum_float(S&& src) {
  f64 s = 0.0;
  f64 c = 0.0;
  bool first = true;
  for_each(src, [&](f64 x) {
    if (first) {
      first = false;
      s = 0.0 + x;
      return true;
    }
    const f64 t = s + x;
    if (std::fabs(s) >= std::fabs(x))
      c += (s - t) + x;
    else
      c += (x - t) + s;
    s = t;
    return true;
  });
  if (c != 0.0 && std::isfinite(c)) s += c;
  return s;
}

// any(x)・all(x)。答えが決まったところで止まる。
template <Source S>
bool any(S&& src) {
  bool r = false;
  for_each(src, [&r](const iter_value_t<S>& x) {
    r = detail::is_truthy(x);
    return !r;
  });
  return r;
}
template <Source S>
bool all(S&& src) {
  bool r = true;
  for_each(src, [&r](const iter_value_t<S>& x) {
    r = detail::is_truthy(x);
    return r;
  });
  return r;
}

namespace detail {
// min（less が true）と max。Python と同じく、より小さい（大きい）ときだけ取り替えるので、同じ値なら最初のもの。
// 空なら（build でも）止まる。
template <bool Less, class S>
iter_value_t<S> min_max(S&& src) {
  iter_value_t<S> best{};
  bool found = false;
  for_each(src, [&](const iter_value_t<S>& x) {
    if (!found || (Less ? x < best : x > best)) {
      best = x;
      found = true;
    }
    return true;
  });
  if (!found) [[unlikely]]
    fail(msg::empty_min_max(Less ? "min" : "max"));
  return best;
}
}  // namespace detail

template <Source S>
iter_value_t<S> min_of(S&& src) {
  return detail::min_max<true>(src);
}
template <Source S>
iter_value_t<S> max_of(S&& src) {
  return detail::min_max<false>(src);
}

namespace detail {
// key つきの min（Less が true）と max。key は要素ごとに先頭から1回ずつ呼ぶ。key の値がより小さい（大きい）ときだけ
// 取り替えるので、同じ値なら最初のもの。空なら（build でも）止まる。
template <bool Less, class S, class F>
iter_value_t<S> min_max_by(S&& src, F& key) {
  using K = std::decay_t<std::invoke_result_t<F&, const iter_value_t<S>&>>;
  iter_value_t<S> best{};
  K best_key{};
  bool found = false;
  for_each(src, [&](const iter_value_t<S>& x) {
    K k = key(x);
    if (!found || (Less ? k < best_key : k > best_key)) {
      best = x;
      best_key = std::move(k);
      found = true;
    }
    return true;
  });
  if (!found) [[unlikely]]
    fail(msg::empty_min_max(Less ? "min" : "max"));
  return best;
}
}  // namespace detail

template <Source S, class F>
iter_value_t<S> min_by(S&& src, F key) {
  return detail::min_max_by<true>(src, key);
}
template <Source S, class F>
iter_value_t<S> max_by(S&& src, F key) {
  return detail::min_max_by<false>(src, key);
}

// a, b = x（x は繰り返しの値）。数が違えば（build でも）止まる。Python と同じく、多いとわかるまで（N + 1 個まで）
// しか取り出さない（map の関数を余分に呼ばない）。少ないときは数を、多いときは「N + 1 個以上」を文言に入れる。
template <std::size_t N, Iterator S>
std::array<iter_value_t<S>, N> unpack_iter(S&& src) {
  std::array<iter_value_t<S>, N> out{};
  std::size_t n = 0;
  for_each(src, [&](const iter_value_t<S>& x) {
    if (n < N) out[n] = x;
    ++n;
    return n <= N;
  });
  if (n > N) [[unlikely]]
    fail(msg::unpack_too_many(static_cast<i64>(N)));
  if (n != N) [[unlikely]]
    fail(msg::unpack_count(static_cast<i64>(N), static_cast<i64>(n)));
  return out;
}

// ---- 文字列と繰り返し ----

// s.split(maxsplit=...)。空白（str.hpp の is_space）で区切り、空の要素は作らない。maxsplit が負なら回数の上限なし。
// 上限まで切った後は、前の空白だけを飛ばし、残りは後ろの空白も含めて1つの要素にする。
inline List<Str> str_split_ws(const Str& s, i64 maxsplit = -1) {
  List<Str> r;
  std::size_t i = 0;
  const std::size_t n = s.size();
  i64 k = 0;
  while (true) {
    while (i < n && detail::is_space(s[i])) ++i;
    if (i == n) return r;
    if (k == maxsplit) {
      r.append(s.substr(i));
      return r;
    }
    std::size_t j = i;
    while (j < n && !detail::is_space(s[j])) ++j;
    r.append(s.substr(i, j - i));
    ++k;
    i = j;
  }
}
inline List<Str> str_split(const Str& s) { return str_split_ws(s); }

// s.split(sep, maxsplit)。sep が空なら（build でも）止まる。maxsplit が負なら回数の上限なし。
inline List<Str> str_split(const Str& s, const Str& sep, i64 maxsplit = -1) {
  if (sep.empty()) [[unlikely]]
    fail(msg::split_empty_sep);
  List<Str> r;
  std::size_t from = 0;
  for (i64 k = 0; k != maxsplit; ++k) {
    const std::size_t p = s.find(sep, from);
    if (p == Str::npos) break;
    r.append(s.substr(from, p - from));
    from = p + sep.size();
  }
  r.append(s.substr(from));
  return r;
}

// sep.join(src)。src の要素は Str。
template <Source S>
Str str_join(const Str& sep, S&& src) {
  Str r;
  bool first = true;
  for_each(src, [&](const Str& x) {
    if (!first) r += sep;
    first = false;
    r += x;
    return true;
  });
  return r;
}

}  // namespace pt

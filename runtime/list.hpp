// SPDX-License-Identifier: CC0-1.0
// potto.hpp から読み込む部品で、単独では完結しない（ほかの部品を potto.hpp の順に前提とする）。
// リスト（pt::List）と長さの決まらないタプル（pt::VTuple）と、その繰り返し。
#pragma once
#include "str.hpp"

namespace pt {

// repr(x)。定義は print.hpp。dict.hpp など print.hpp より前の部品が、型の決まらない要素に使えるように、ここで宣言する。
template <class T>
Str repr(const T& x);

namespace detail {
// 要素の入れ物。bool を std::vector<bool> に入れると get が参照を返せないので、すべての要素をこれで包む。
template <class T>
struct Slot {
  T v;
};

template <class T>
struct ListBox {
  i64 rc = 1;
  std::vector<Slot<T>> items;
};

// 添字 i（負なら後ろから）を 0 以上 n 未満の位置にする。範囲外は POTTO_CHECKED のときだけ検査する。
inline std::size_t list_pos(i64 i, i64 n) {
  const i64 j = i < 0 ? i + n : i;
  if (checked && (j < 0 || j >= n)) [[unlikely]]
    fail(msg::list_index_out_of_range(i, n));
  return static_cast<std::size_t>(j);
}
}  // namespace detail

// 共有するハンドル。コピーは同じリストを指す。中身を変えるメソッドも const である（ハンドルの const は中身を守らない）。
// 参照カウントは非アトミックで、循環した参照は回収しない。
template <class T>
class List {
 public:
  List() : box_(new detail::ListBox<T>()) {}
  List(std::initializer_list<T> xs) : box_(new detail::ListBox<T>()) {
    box_->items.reserve(xs.size());
    for (const T& x : xs) box_->items.push_back({x});
  }
  List(const List& o) noexcept : box_(o.box_) { ++box_->rc; }
  List(List&& o) noexcept : box_(o.box_) { o.box_ = nullptr; }
  List& operator=(const List& o) noexcept {
    if (this != &o) {
      ++o.box_->rc;
      release();
      box_ = o.box_;
    }
    return *this;
  }
  List& operator=(List&& o) noexcept {
    if (this != &o) {
      release();
      box_ = o.box_;
      o.box_ = nullptr;
    }
    return *this;
  }
  ~List() { release(); }

  i64 len() const { return static_cast<i64>(box_->items.size()); }
  // 参照は、リストを変えるまで有効。
  const T& get(i64 i) const { return v()[detail::list_pos(i, len())].v; }
  void set(i64 i, T x) const { v()[detail::list_pos(i, len())].v = std::move(x); }
  void append(T x) const { v().push_back({std::move(x)}); }
  // 要素 n 個分の領域を先に取る（io.hpp の read_list が使う）。
  void reserve(i64 n) const { v().reserve(static_cast<std::size_t>(n)); }
  T pop() const {
    if (checked && v().empty()) [[unlikely]]
      fail(msg::pop_empty);
    T x = std::move(v().back().v);
    v().pop_back();
    return x;
  }
  T pop(i64 i) const {
    if (checked && v().empty()) [[unlikely]]
      fail(msg::pop_empty);
    const std::size_t j = detail::list_pos(i, len());
    T x = std::move(v()[j].v);
    v().erase(v().begin() + static_cast<std::ptrdiff_t>(j));
    return x;
  }
  // Python と同じく、範囲の外は端に寄せる。
  void insert(i64 i, T x) const {
    const i64 n = len();
    if (i < 0) i = std::max<i64>(i + n, 0);
    if (i > n) i = n;
    v().insert(v().begin() + static_cast<std::ptrdiff_t>(i), {std::move(x)});
  }
  // a.extend(a) も可。reserve で大きさをちょうどに決めると、繰り返したときに容量が倍々に増えず遅くなるので使わない。
  void extend(const List& b) const {
    if (box_ == b.box_) {
      const std::size_t n = v().size();
      for (std::size_t j = 0; j < n; ++j) v().push_back(v()[j]);
    } else {
      v().insert(v().end(), b.v().begin(), b.v().end());
    }
  }
  // del a[i]。
  void erase(i64 i) const {
    const std::size_t j = detail::list_pos(i, len());
    v().erase(v().begin() + static_cast<std::ptrdiff_t>(j));
  }
  void remove(const T& x) const { erase(find(x)); }
  i64 index(const T& x) const { return find(x); }
  i64 count(const T& x) const {
    i64 c = 0;
    for (const auto& s : v()) c += s.v == x;
    return c;
  }
  void reverse() const { std::reverse(v().begin(), v().end()); }
  // 安定な並べ替え。reverse は比較を逆にする（Python と同じく、等しい要素は元の順のまま）。
  void sort(bool reverse) const {
    if (reverse)
      std::stable_sort(v().begin(), v().end(), [](const detail::Slot<T>& a, const detail::Slot<T>& b) { return b.v < a.v; });
    else
      std::stable_sort(v().begin(), v().end(), [](const detail::Slot<T>& a, const detail::Slot<T>& b) { return a.v < b.v; });
  }
  // key で安定に並べ替える（iter.hpp の sort_by が、ハンドルのコピーで呼ぶ）。key は要素ごとに先頭から1回ずつ、
  // 並べる前に呼ぶ。Python と同じく、key を呼ぶ間、リストは空に見える（要素は取り出して持つので、key がリストを
  // 変えても要素は無事）。key がリストを変えたら（要素がある、または一度でも領域を取った）、build でも止まる
  // （検査は O(1)）。reverse は比較を逆にする（等しい要素は元の順のまま）。
  template <class F>
  void sort_by(F& key, bool reverse) const {
    std::vector<detail::Slot<T>> items = std::exchange(v(), {});
    using K = std::decay_t<std::invoke_result_t<F&, const T&>>;
    std::vector<K> keys;
    keys.reserve(items.size());
    for (const auto& s : items) keys.push_back(key(s.v));
    if (!v().empty() || v().capacity() != 0) [[unlikely]]
      fail(msg::list_changed_in_sort);
    std::vector<std::size_t> order(items.size());
    std::iota(order.begin(), order.end(), std::size_t{0});
    if (reverse)
      std::stable_sort(order.begin(), order.end(), [&keys](std::size_t a, std::size_t b) { return keys[b] < keys[a]; });
    else
      std::stable_sort(order.begin(), order.end(), [&keys](std::size_t a, std::size_t b) { return keys[a] < keys[b]; });
    std::vector<detail::Slot<T>> sorted;
    sorted.reserve(items.size());
    for (std::size_t i : order) sorted.push_back(std::move(items[i]));
    v() = std::move(sorted);
  }
  void clear() const { v().clear(); }
  List copy() const {
    List r;
    r.v() = v();
    return r;
  }
  // a[lo:hi:step]。新しいリスト。要素はハンドルごとコピーする（中のリストは共有）。
  List slice(std::optional<i64> lo, std::optional<i64> hi, std::optional<i64> step) const {
    const SliceRange s = slice_range(len(), lo, hi, step);
    List r;
    if (s.count == 0) return r;
    const auto n = static_cast<std::size_t>(s.count);
    r.v().reserve(n);
    if (s.step == 1) {
      const auto first = v().begin() + static_cast<std::ptrdiff_t>(s.start);
      r.v().insert(r.v().end(), first, first + static_cast<std::ptrdiff_t>(n));
    } else {
      i64 p = s.start;
      for (std::size_t k = 0; k < n; ++k) {
        r.v().push_back(v()[static_cast<std::size_t>(p)]);
        if (k + 1 < n) p += s.step;  // 最後の後には進めない（あふれうる）
      }
    }
    return r;
  }
  // a * n。n <= 0 なら空。要素はハンドルごとコピーする（中のリストは共有）。
  List repeat(i64 n) const {
    List r;
    if (n <= 0 || v().empty()) return r;
    std::size_t total;
    if (__builtin_mul_overflow(v().size(), static_cast<u64>(n), &total)) throw std::length_error("List::repeat");
    r.v().reserve(total);
    for (i64 k = 0; k < n; ++k) r.v().insert(r.v().end(), v().begin(), v().end());
    return r;
  }
  // a *= n。空のリストは n が大きくてもすぐに返す（外の繰り返しを n - 1 回回さない）。
  void repeat_in_place(i64 n) const {
    if (n <= 0) return clear();
    if (v().empty()) return;
    const std::size_t m = v().size();
    std::size_t total;
    if (__builtin_mul_overflow(m, static_cast<u64>(n), &total)) throw std::length_error("List::repeat_in_place");
    v().reserve(total);
    for (i64 k = 1; k < n; ++k)
      for (std::size_t j = 0; j < m; ++j) v().push_back(v()[j]);
  }
  // 指しているリストの番号（同じリストなら同じ）。repr の途中かどうか（pt::ReprGuard）を覚えるのに使う。
  u64 id() const noexcept { return static_cast<u64>(reinterpret_cast<std::uintptr_t>(box_)); }

 private:
  detail::ListBox<T>* box_;

  std::vector<detail::Slot<T>>& v() const { return box_->items; }
  void release() noexcept {
    if (box_ != nullptr && --box_->rc == 0) delete box_;
  }
  // x と等しい最初の要素の位置。なければ（build でも）止まる。
  i64 find(const T& x) const {
    for (std::size_t j = 0; j < v().size(); ++j)
      if (v()[j].v == x) return static_cast<i64>(j);
    fail(msg::not_in_list(pt::repr(x)));
  }
};

template <class T>
List<T> operator+(const List<T>& a, const List<T>& b) {
  List<T> r = a.copy();
  r.extend(b);
  return r;
}
template <class T>
bool operator==(const List<T>& a, const List<T>& b) {
  if (a.len() != b.len()) return false;
  for (i64 i = 0; i < a.len(); ++i)
    if (!(a.get(i) == b.get(i))) return false;
  return true;
}
// 辞書順。
template <class T>
auto operator<=>(const List<T>& a, const List<T>& b) {
  const i64 n = std::min(a.len(), b.len());
  using R = decltype(a.get(0) <=> b.get(0));
  for (i64 i = 0; i < n; ++i)
    if (!(a.get(i) == b.get(i))) return static_cast<R>(a.get(i) <=> b.get(i));
  return static_cast<R>(a.len() <=> b.len());
}

template <class T>
class VTuple;

namespace detail {
// ほかのどこからも指されていないリスト l を、複製せずにタプルにする。
template <class T>
VTuple<T> adopt_vtuple(List<T> l);
}  // namespace detail

// 長さの決まらないタプル（tuple[T, ...]）。読み出しだけで、作った後は変えない。
template <class T>
class VTuple {
 public:
  VTuple() = default;
  i64 len() const { return l_.len(); }
  const T& get(i64 i) const { return l_.get(i); }
  VTuple slice(std::optional<i64> lo, std::optional<i64> hi, std::optional<i64> step) const {
    return VTuple(l_.slice(lo, hi, step));
  }
  friend VTuple operator+(const VTuple& a, const VTuple& b) { return VTuple(a.l_ + b.l_); }
  friend bool operator==(const VTuple& a, const VTuple& b) { return a.l_ == b.l_; }
  friend auto operator<=>(const VTuple& a, const VTuple& b) { return a.l_ <=> b.l_; }
  // 指しているタプルの番号（List::id）。
  u64 id() const noexcept { return l_.id(); }

 private:
  explicit VTuple(List<T> l) : l_(std::move(l)) {}
  friend VTuple detail::adopt_vtuple<T>(List<T>);
  List<T> l_;
};

namespace detail {
template <class T>
VTuple<T> adopt_vtuple(List<T> l) {
  return VTuple<T>(std::move(l));
}
}  // namespace detail

// tuple(a)。タプルは作った後に変わらないので、リストを複製する。ほかの繰り返しからは iter.hpp の to_vtuple で作る。
template <class T>
VTuple<T> to_vtuple(const List<T>& a) {
  return detail::adopt_vtuple(a.copy());
}

// 繰り返し。next(out) は次の要素を out に入れて true、なければ false。要素の型は value_type。
// リストの繰り返しは元のハンドルのコピーを持ち、毎回いまの長さと比べる（Python のリストの反復子と同じ）。
template <class T, class C>
class IndexIter {
 public:
  using value_type = T;
  explicit IndexIter(C c) : c_(std::move(c)) {}
  bool next(T& out) {
    if (i_ >= c_.len()) return false;
    out = c_.get(i_++);
    return true;
  }

 private:
  C c_;
  i64 i_ = 0;
};
template <class T>
auto iter(const List<T>& a) {
  return IndexIter<T, List<T>>(a);
}
template <class T>
auto iter(const VTuple<T>& a) {
  return IndexIter<T, VTuple<T>>(a);
}

// 文字列は1バイトずつの Str。回している間に元の変数が変わっても影響しないよう、複製を持つ。
class StrIter {
 public:
  using value_type = Str;
  explicit StrIter(Str s) : s_(std::move(s)) {}
  bool next(Str& out) {
    if (i_ >= s_.size()) return false;
    out.assign(1, s_[i_++]);
    return true;
  }

 private:
  Str s_;
  std::size_t i_ = 0;
};
inline StrIter iter(const Str& s) { return StrIter(s); }

namespace detail {
template <std::size_t N, class C, std::size_t... I>
auto unpack_impl(const C& c, std::index_sequence<I...>) {
  return std::array<std::decay_t<decltype(c.get(0))>, N>{c.get(static_cast<i64>(I))...};
}
}  // namespace detail

// a, b = xs。数が違えば（build でも）止まる。
template <std::size_t N, class T>
std::array<T, N> unpack(const List<T>& a) {
  if (a.len() != static_cast<i64>(N)) [[unlikely]]
    fail(msg::unpack_count(static_cast<i64>(N), a.len()));
  return detail::unpack_impl<N>(a, std::make_index_sequence<N>());
}
template <std::size_t N, class T>
std::array<T, N> unpack(const VTuple<T>& a) {
  if (a.len() != static_cast<i64>(N)) [[unlikely]]
    fail(msg::unpack_count(static_cast<i64>(N), a.len()));
  return detail::unpack_impl<N>(a, std::make_index_sequence<N>());
}

}  // namespace pt

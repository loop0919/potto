// SPDX-License-Identifier: CC0-1.0
// potto.hpp から読み込む部品で、単独では完結しない（ほかの部品を potto.hpp の順に前提とする）。
// ハッシュと、入れた順を保つ辞書（pt::Dict）・集合（pt::Set）と、その繰り返し。
#pragma once
#include "list.hpp"

namespace pt {

namespace detail {
inline u64 splitmix64(u64 x) {
  x += 0x9e3779b97f4a7c15ULL;
  x = (x ^ (x >> 30)) * 0xbf58476d1ce4e5b9ULL;
  x = (x ^ (x >> 27)) * 0x94d049bb133111ebULL;
  return x ^ (x >> 31);
}
// 実行ごとに変わる種。回す順は入れた順なので、出力には表れない。
inline const u64 hash_seed = splitmix64(static_cast<u64>(std::chrono::steady_clock::now().time_since_epoch().count()) ^
                                        reinterpret_cast<std::uintptr_t>(&hash_seed));
}  // namespace detail

u64 hash(i64 x);
u64 hash(bool x);
u64 hash(const Str& s);
template <class... T>
u64 hash(const std::tuple<T...>& t);
template <class T>
u64 hash(const VTuple<T>& a);

inline u64 hash(i64 x) { return detail::splitmix64(static_cast<u64>(x) ^ detail::hash_seed); }
inline u64 hash(bool x) { return pt::hash(static_cast<i64>(x)); }
inline u64 hash(const Str& s) { return detail::splitmix64(std::hash<std::string_view>{}(s) ^ detail::hash_seed); }
template <class... T>
u64 hash(const std::tuple<T...>& t) {
  u64 h = detail::hash_seed;
  std::apply([&h](const auto&... xs) { ((h = detail::splitmix64(h ^ pt::hash(xs))), ...); }, t);
  return h;
}
template <class T>
u64 hash(const VTuple<T>& a) {
  u64 h = detail::hash_seed ^ static_cast<u64>(a.len());
  for (i64 i = 0; i < a.len(); ++i) h = detail::splitmix64(h ^ pt::hash(a.get(i)));
  return h;
}

template <class K, class V>
class Dict;

namespace detail {
template <class K, class V>
struct DictEntry {
  u64 h;
  K k;
  V v;
  bool live;
};

// CPython の辞書と同じ形。entries は入れた順（消した要素は live=false の印だけ残す）、
// index は開番地法の表（-1 は空き、-2 は消した跡、0 以上は entries の位置）。
template <class K, class V>
struct DictBox {
  i64 rc = 1;
  std::vector<DictEntry<K, V>> entries;
  std::vector<std::int32_t> index;
  std::size_t dead = 0;
  u64 mods = 0;  // キーを足した・消した回数。値の上書きは数えない。
};

inline constexpr std::int32_t slot_empty = -1;
inline constexpr std::int32_t slot_dummy = -2;

enum class IterMode { keys, values, items };

template <class K, class V, IterMode M, bool IsSet>
class DictIter;
}  // namespace detail

// 共有するハンドル。コピーは同じ辞書を指す。中身を変えるメソッドも const である。
// 回す順は入れた順で、上書きは順を変えず、消して入れ直したキーは最後に回る。
template <class K, class V>
class Dict {
 public:
  Dict() : box_(new detail::DictBox<K, V>()) {}
  Dict(std::initializer_list<std::pair<K, V>> xs) : Dict() {
    for (const auto& p : xs) set(p.first, p.second);
  }
  Dict(const Dict& o) noexcept : box_(o.box_) { ++box_->rc; }
  Dict(Dict&& o) noexcept : box_(o.box_) { o.box_ = nullptr; }
  Dict& operator=(const Dict& o) noexcept {
    if (this != &o) {
      ++o.box_->rc;
      release();
      box_ = o.box_;
    }
    return *this;
  }
  Dict& operator=(Dict&& o) noexcept {
    if (this != &o) {
      release();
      box_ = o.box_;
      o.box_ = nullptr;
    }
    return *this;
  }
  ~Dict() { release(); }

  i64 len() const { return static_cast<i64>(b().entries.size() - b().dead); }
  bool contains(const K& k) const { return slot_of(k, pt::hash(k)) >= 0; }
  // 参照は、辞書を変えるまで有効。ないキーは（build でも）止まる。
  const V& get(const K& k) const {
    const i64 s = slot_of(k, pt::hash(k));
    if (s < 0) [[unlikely]]
      fail(msg::key_not_in_dict(pt::repr(k)));
    return b().entries[static_cast<std::size_t>(b().index[static_cast<std::size_t>(s)])].v;
  }
  V get_or(const K& k, V def) const {
    const i64 s = slot_of(k, pt::hash(k));
    if (s < 0) return def;
    return b().entries[static_cast<std::size_t>(b().index[static_cast<std::size_t>(s)])].v;
  }
  void set(K k, V v) const {
    const u64 h = pt::hash(k);
    const i64 s = slot_of(k, h);
    if (s >= 0) {
      b().entries[static_cast<std::size_t>(b().index[static_cast<std::size_t>(s)])].v = std::move(v);
      return;
    }
    insert_new(h, std::move(k), std::move(v));
  }
  V pop(const K& k) const {
    const i64 s = slot_of(k, pt::hash(k));
    if (s < 0) [[unlikely]]
      fail(msg::key_not_in_dict(pt::repr(k)));
    return remove_slot(s);
  }
  V pop_or(const K& k, V def) const {
    const i64 s = slot_of(k, pt::hash(k));
    if (s < 0) return def;
    return remove_slot(s);
  }
  V setdefault(K k, V def) const {
    const u64 h = pt::hash(k);
    const i64 s = slot_of(k, h);
    if (s >= 0) return b().entries[static_cast<std::size_t>(b().index[static_cast<std::size_t>(s)])].v;
    insert_new(h, std::move(k), def);
    return def;
  }
  // del d[k]。ないキーは（build でも）止まる。
  void erase(const K& k) const { (void)pop(k); }
  void clear() const {
    b().entries.clear();
    b().index.clear();
    b().dead = 0;
    ++b().mods;
  }
  Dict copy() const {
    // 消した要素は値を取り出した後の空の状態なので、コピーせず、生きている要素だけを写す。
    Dict r;
    auto& rb = r.b();
    rb.entries.reserve(b().entries.size() - b().dead);
    for (const auto& e : b().entries)
      if (e.live) rb.entries.push_back(e);
    r.rebuild();
    return r;
  }
  // 同じ辞書を指しているか。
  bool same_as(const Dict& o) const { return box_ == o.box_; }
  // 指している辞書の番号（同じ辞書なら同じ）。repr の途中かどうか（pt::ReprGuard）を覚えるのに使う。
  u64 id() const noexcept { return static_cast<u64>(reinterpret_cast<std::uintptr_t>(box_)); }
  // 入れた順の pos 番目から先で、生きている最初の要素のキーと値を k と v にコピーし、pos をその次にする。なければ
  // false。繰り返しと違い、キーの増減を確かめない（print.hpp の辞書の repr が、Python と同じく、利用者の __repr__ が
  // 辞書を変えても続けるため）。毎回いまの大きさと比べるので、詰め直しで entries が縮んでも安全である。
  bool entry_from(std::size_t& pos, K& k, V& v) const {
    const auto& es = b().entries;
    while (pos < es.size()) {
      const auto& e = es[pos++];
      if (!e.live) continue;
      k = e.k;
      v = e.v;
      return true;
    }
    return false;
  }
  // 順によらない比較。
  friend bool operator==(const Dict& x, const Dict& y) {
    if (x.len() != y.len()) return false;
    for (const auto& e : x.b().entries) {
      if (!e.live) continue;
      const i64 s = y.slot_of(e.k, e.h);
      if (s < 0 || !(y.b().entries[static_cast<std::size_t>(y.b().index[static_cast<std::size_t>(s)])].v == e.v))
        return false;
    }
    return true;
  }

 private:
  template <class, class, detail::IterMode, bool>
  friend class detail::DictIter;
  // 要素の配列が大きくなるとき、消した要素（値が空）をコピーしてしまわないよう、必ず移動させる。
  static_assert(std::is_nothrow_move_constructible_v<detail::DictEntry<K, V>>);
  detail::DictBox<K, V>* box_;

  detail::DictBox<K, V>& b() const { return *box_; }
  void release() noexcept {
    if (box_ != nullptr && --box_->rc == 0) delete box_;
  }

  // k の index 上の位置。なければ -1。
  i64 slot_of(const K& k, u64 h) const {
    const auto& ix = b().index;
    if (ix.empty()) return -1;
    const std::size_t mask = ix.size() - 1;
    std::size_t i = h & mask;
    u64 perturb = h;
    for (;;) {
      const std::int32_t e = ix[i];
      if (e == detail::slot_empty) return -1;
      if (e >= 0) {
        const auto& en = b().entries[static_cast<std::size_t>(e)];
        if (en.h == h && en.k == k) return static_cast<i64>(i);
      }
      perturb >>= 5;
      i = (i * 5 + perturb + 1) & mask;
    }
  }
  // index を作り直す。live の要素だけを前に詰める。表の大きさは要素数の3倍以上にして、倍々に増える。
  void rebuild() const {
    auto& bx = b();
    if (bx.dead != 0) {
      std::size_t w = 0;
      for (std::size_t r = 0; r < bx.entries.size(); ++r)
        if (bx.entries[r].live) {
          if (w != r) bx.entries[w] = std::move(bx.entries[r]);
          ++w;
        }
      bx.entries.erase(bx.entries.begin() + static_cast<std::ptrdiff_t>(w), bx.entries.end());
      bx.dead = 0;
    }
    std::size_t cap = 8;
    while (cap < (bx.entries.size() + 1) * 3) cap *= 2;
    bx.index.assign(cap, detail::slot_empty);
    const std::size_t mask = cap - 1;
    for (std::size_t n = 0; n < bx.entries.size(); ++n) {
      std::size_t i = bx.entries[n].h & mask;
      u64 perturb = bx.entries[n].h;
      while (bx.index[i] != detail::slot_empty) {
        perturb >>= 5;
        i = (i * 5 + perturb + 1) & mask;
      }
      bx.index[i] = static_cast<std::int32_t>(n);
    }
  }
  // k がないことがわかっているときに、最後に足す。
  void insert_new(u64 h, K k, V v) const {
    auto& bx = b();
    // 表の使用中（entries の数に等しい）が 2/3 を超えないようにする。
    if ((bx.entries.size() + 1) * 3 > bx.index.size() * 2) rebuild();
    const std::size_t mask = bx.index.size() - 1;
    std::size_t i = h & mask;
    u64 perturb = h;
    while (bx.index[i] >= 0) {
      perturb >>= 5;
      i = (i * 5 + perturb + 1) & mask;
    }
    bx.index[i] = static_cast<std::int32_t>(bx.entries.size());
    bx.entries.push_back({h, std::move(k), std::move(v), true});
    ++bx.mods;
  }
  // index 上の位置 s の要素を消して、値を返す。消した印が半分を超えたら詰め直す。
  V remove_slot(i64 s) const {
    auto& bx = b();
    auto& slot = bx.index[static_cast<std::size_t>(s)];
    auto& en = bx.entries[static_cast<std::size_t>(slot)];
    V v = std::move(en.v);
    en.live = false;
    slot = detail::slot_dummy;
    ++bx.dead;
    ++bx.mods;
    if (bx.dead * 2 > bx.entries.size()) rebuild();
    return v;
  }
};

namespace detail {
// 繰り返し。ハンドルのコピーを持ち、entries を添字で辿って印のついた要素を飛ばす。
// run では、キーを足した・消した回数を最初の要素を取りに行く時点と比べ、変わっていれば止める（最後の「もうない」の確認も含む）。
// build では検査しない。詰め直しで entries が縮んでも、毎回大きさと比べるので安全である。
template <class K, class V, IterMode M, bool IsSet>
class DictIter {
 public:
  using Out = std::conditional_t<M == IterMode::keys, K, std::conditional_t<M == IterMode::values, V, std::tuple<K, V>>>;
  using value_type = Out;
  explicit DictIter(Dict<K, V> d) : d_(std::move(d)) {}
  bool next(Out& out) {
    const auto& bx = *d_.box_;
    if (checked) {
      if (!started_) {
        started_ = true;
        mods_ = bx.mods;
      } else if (bx.mods != mods_) [[unlikely]] {
        fail(IsSet ? msg::set_changed_in_iteration : msg::dict_changed_in_iteration);
      }
    }
    while (pos_ < bx.entries.size()) {
      const auto& e = bx.entries[pos_++];
      if (!e.live) continue;
      if constexpr (M == IterMode::keys)
        out = e.k;
      else if constexpr (M == IterMode::values)
        out = e.v;
      else
        out = Out(e.k, e.v);
      return true;
    }
    return false;
  }

 private:
  Dict<K, V> d_;
  std::size_t pos_ = 0;
  u64 mods_ = 0;
  bool started_ = false;
};
}  // namespace detail

// 辞書のキーを回す。
template <class K, class V>
auto iter(const Dict<K, V>& d) {
  return detail::DictIter<K, V, detail::IterMode::keys, false>(d);
}
template <class K, class V>
auto dict_values(const Dict<K, V>& d) {
  return detail::DictIter<K, V, detail::IterMode::values, false>(d);
}
template <class K, class V>
auto dict_items(const Dict<K, V>& d) {
  return detail::DictIter<K, V, detail::IterMode::items, false>(d);
}

// 共有するハンドル。入れた順を保つ。中身は値のない辞書で持つ。
template <class T>
class Set {
 public:
  Set() = default;
  Set(std::initializer_list<T> xs) {
    for (const T& x : xs) add(x);
  }
  i64 len() const { return d_.len(); }
  bool contains(const T& x) const { return d_.contains(x); }
  void add(T x) const { d_.set(std::move(x), None{}); }
  // ない要素は（build でも）止まる。
  void remove(const T& x) const {
    if (!d_.contains(x)) [[unlikely]]
      fail(msg::not_in_set(pt::repr(x)));
    d_.erase(x);
  }
  void discard(const T& x) const {
    if (d_.contains(x)) d_.erase(x);
  }
  void clear() const { d_.clear(); }
  Set copy() const {
    Set r;
    r.d_ = d_.copy();
    return r;
  }
  void update_or(const Set& o) const {
    if (same(o)) return;
    auto it = iter(o);
    T x;
    while (it.next(x)) add(x);
  }
  void update_and(const Set& o) const {
    if (same(o)) return;
    std::vector<T> gone;
    auto it = iter(*this);
    T x;
    while (it.next(x))
      if (!o.contains(x)) gone.push_back(x);
    for (const T& g : gone) d_.erase(g);
  }
  void update_sub(const Set& o) const {
    if (same(o)) return clear();
    auto it = iter(o);
    T x;
    while (it.next(x)) discard(x);
  }
  void update_xor(const Set& o) const {
    if (same(o)) return clear();
    auto it = iter(o);
    T x;
    while (it.next(x)) {
      if (contains(x))
        d_.erase(x);
      else
        add(x);
    }
  }
  // 繰り返しと比較のために、中の辞書を見せる。
  const Dict<T, None>& table() const { return d_; }

 private:
  Dict<T, None> d_;
  bool same(const Set& o) const { return d_.same_as(o.d_); }
};

template <class T>
auto iter(const Set<T>& s) {
  return detail::DictIter<T, None, detail::IterMode::keys, true>(s.table());
}

// 結果の順：a | b は a の後に b にだけある要素、a & b と a - b は a の順、a ^ b は a にだけある要素の後に b にだけある要素。
template <class T>
Set<T> operator|(const Set<T>& a, const Set<T>& b) {
  Set<T> r = a.copy();
  r.update_or(b);
  return r;
}
template <class T>
Set<T> operator&(const Set<T>& a, const Set<T>& b) {
  Set<T> r;
  auto it = pt::iter(a);
  T x;
  while (it.next(x))
    if (b.contains(x)) r.add(x);
  return r;
}
template <class T>
Set<T> operator-(const Set<T>& a, const Set<T>& b) {
  Set<T> r;
  auto it = pt::iter(a);
  T x;
  while (it.next(x))
    if (!b.contains(x)) r.add(x);
  return r;
}
template <class T>
Set<T> operator^(const Set<T>& a, const Set<T>& b) {
  Set<T> r = a - b;
  auto it = pt::iter(b);
  T x;
  while (it.next(x))
    if (!a.contains(x)) r.add(x);
  return r;
}
// 順によらない比較。
template <class T>
bool operator==(const Set<T>& a, const Set<T>& b) {
  return a.table() == b.table();
}

}  // namespace pt

// SPDX-License-Identifier: CC0-1.0
// オブジェクトのハンドル（pt::Obj）と特殊メソッドへのつなぎの単体テスト。tests/runtime.rs が runtime_test.cpp と同じ組み合わせで動かす。
#include "potto.hpp"

using pt::i64;
using pt::Str;

static int failures = 0;

#define CHECK(e)                                                                           \
  do {                                                                                     \
    if (!(e)) {                                                                            \
      std::fprintf(stderr, "object_test.cpp:%d: CHECK(%s) が失敗しました\n", __LINE__, #e); \
      ++failures;                                                                          \
    }                                                                                      \
  } while (0)

// 生成したコードが書くものと同じ形のつなぎ。
struct P {
  i64 x;
};
inline pt::Str pt_str(const pt::Obj<P>& p) { return "P(" + pt::to_str(p->x) + ")"; }
inline pt::Str pt_repr(const pt::Obj<P>& p) { return pt_str(p); }
inline bool pt_eq(const pt::Obj<P>& a, const pt::Obj<P>& b) { return a->x == b->x; }
inline pt::u64 pt_hash(const pt::Obj<P>& p) { return pt::hash(p->x); }
inline bool pt_lt(const pt::Obj<P>& a, const pt::Obj<P>& b) { return a->x < b->x; }

// pt_eq がいつも false のクラス。
struct Q {
  i64 x;
};
inline pt::Str pt_str(const pt::Obj<Q>&) { return "Q"; }
inline pt::Str pt_repr(const pt::Obj<Q>&) { return "Q"; }
inline bool pt_eq(const pt::Obj<Q>&, const pt::Obj<Q>&) { return false; }
inline pt::u64 pt_hash(const pt::Obj<Q>& q) { return pt::hash(q->x); }
inline bool pt_lt(const pt::Obj<Q>&, const pt::Obj<Q>&) { return false; }

struct V : pt::ValueObj {
  i64 x;
};
inline pt::Str pt_str(const V& v) { return "V(" + pt::to_str(v.x) + ")"; }
inline pt::Str pt_repr(const V& v) { return pt_str(v); }
inline bool pt_eq(const V& a, const V& b) { return a.x == b.x; }
inline pt::u64 pt_hash(const V& v) { return pt::hash(v.x); }
inline bool pt_lt(const V& a, const V& b) { return a.x < b.x; }

static V mkv(i64 x) {
  V v;
  v.x = x;
  return v;
}

struct Node {
  pt::Obj<Node> next;
  i64 x;
};

// 自分を含みうる dataclass（生成したコードが書く pt_repr と同じ形）。
struct Ring {
  i64 v;
  pt::List<pt::Obj<Ring>> xs;
};
inline pt::Str pt_repr(const pt::Obj<Ring>& x) {
  pt::ReprGuard guard(x.id());
  if (guard.busy()) return "...";
  return "Ring(v=" + pt::repr(x->v) + ", xs=" + pt::repr(x->xs) + ")";
}
inline pt::Str pt_str(const pt::Obj<Ring>& x) { return pt_repr(x); }

// 利用者の __repr__ が、自分を入れた入れ物を repr する。kind で、どの入れ物かを選ぶ。
struct Back {
  i64 kind;
};
static pt::List<pt::Obj<Back>> back_list;
static pt::Dict<i64, pt::Obj<Back>> back_dict;
static pt::Set<pt::Obj<Back>> back_set;
static pt::VTuple<pt::Obj<Back>> back_tuple;
inline pt::Str pt_repr(const pt::Obj<Back>& b) {
  switch (b->kind) {
    case 0:
      return "L" + pt::repr(back_list);
    case 1:
      return "D" + pt::repr(back_dict);
    case 2:
      return "S" + pt::repr(back_set);
    default:
      return "T" + pt::repr(back_tuple);
  }
}
inline pt::Str pt_str(const pt::Obj<Back>& b) { return pt_repr(b); }
inline bool pt_eq(const pt::Obj<Back>& a, const pt::Obj<Back>& b) { return a.same(b); }
inline pt::u64 pt_hash(const pt::Obj<Back>& b) { return pt::hash(static_cast<i64>(b.id() >> 4)); }

// 利用者の __repr__ が、自分を入れた長さの決まったタプル（std::tuple）を repr する。kind で、どのタプルかを選ぶ。
struct Fixed {
  i64 kind;
};
static std::tuple<pt::Obj<Fixed>, pt::f64, Str> fixed_tuple;
static std::tuple<std::tuple<pt::Obj<Fixed>, i64>, i64> fixed_nested;
inline pt::Str pt_repr(const pt::Obj<Fixed>& f) {
  return f->kind == 0 ? "F" + pt::repr(fixed_tuple) : "G" + pt::repr(fixed_nested);
}
inline pt::Str pt_str(const pt::Obj<Fixed>& f) { return pt_repr(f); }

// 値の構造体（生成したコードが書く pt_same と同じ形）。
struct W : pt::ValueObj {
  i64 x;
  pt::f64 y;
};
inline pt::Str pt_repr(const W& w) { return "W(" + pt::repr(w.x) + ")"; }
inline pt::Str pt_str(const W& w) { return pt_repr(w); }
inline bool pt_same(const W& a, const W& b) {
  return pt::detail::same_item(a.x, b.x) && pt::detail::same_item(a.y, b.y);
}

// 壊されたときに数える。
static int destroyed = 0;
struct Tracker {
  Tracker() = default;
  Tracker(const Tracker&) = delete;
  ~Tracker() { ++destroyed; }
};
struct T1 {
  Tracker t;
};
struct Chain {
  Tracker t;
  pt::Obj<T1> inner;
};

static void lifetime() {
  destroyed = 0;
  {
    auto a = pt::Obj<T1>::make();
    auto b = a;
    auto c = std::move(b);
    a = a;
    auto& ar = a;
    a = std::move(ar);
    auto d = c;
    CHECK(destroyed == 0);
    a = pt::Obj<T1>{};
    c = pt::Obj<T1>{};
    CHECK(destroyed == 0);
  }
  CHECK(destroyed == 1);
  destroyed = 0;
  {
    auto c = pt::Obj<Chain>::make();
    c->inner = pt::Obj<T1>::make();
    CHECK(destroyed == 0);
  }
  CHECK(destroyed == 2);  // Chain と、それだけが持つ T1
  // 代入元が手放すオブジェクトの中にある（cur = cur->next）。
  auto n1 = pt::Obj<Node>::make(pt::Obj<Node>{}, i64{1});
  auto n2 = pt::Obj<Node>::make(n1, i64{2});
  n1 = pt::Obj<Node>{};
  n2 = n2->next;  // コピー
  CHECK(n2->x == 1);
  auto m2 = pt::Obj<Node>::make(pt::Obj<Node>::make(pt::Obj<Node>{}, i64{1}), i64{2});
  m2 = std::move(m2->next);  // ムーブ
  CHECK(m2->x == 1);
  auto s = pt::Obj<Node>::make(pt::Obj<Node>{}, i64{3});
  auto& r = s;
  s = r;
  s = std::move(r);
  CHECK(s->x == 3);
}

static void handle() {
  auto a = pt::Obj<P>::make(1);
  auto b = a;
  b->x = 5;
  CHECK(a->x == 5 && a.same(b) && a.id() == b.id());
  auto c = pt::Obj<P>::make(2);
  CHECK(!a.same(c) && a.id() != c.id());
  pt::Obj<P> e;
  CHECK(e.same(pt::Obj<P>{}));
  e = a;
  CHECK(e.same(a));
  e = std::move(c);
  CHECK(e->x == 2);
  CHECK(pt::truthy(a));
}

static void printing() {
  auto a = pt::Obj<P>::make(5);
  auto c = pt::Obj<P>::make(2);
  CHECK(pt::to_str(pt::List<pt::Obj<P>>{a, c}) == "[P(5), P(2)]");
  CHECK(pt::to_str(a) == "P(5)");
  CHECK(pt::repr(a) == "P(5)");
  CHECK(pt::repr(std::tuple{a, i64{1}}) == "(P(5), 1)");
  auto v = mkv(3);
  CHECK(pt::to_str(v) == "V(3)" && pt::repr(v) == "V(3)");
  CHECK(pt::truthy(v));
  // __repr__ のないクラスの既定の形（Python の object.__repr__ と同じ。16進は id）。
  CHECK(pt::object_repr("P", 0x7f3a00c0) == "<__main__.P object at 0x7f3a00c0>");
  CHECK(pt::object_repr("名前", 0) == "<__main__.名前 object at 0x0>");
  CHECK(pt::object_repr("P", a.id()).ends_with(">") && a.id() != 0);
  // repr の途中の同じオブジェクトは ...（Python の reprlib.recursive_repr と同じ）。終われば忘れる。
  auto r = pt::Obj<Ring>::make(1, pt::List<pt::Obj<Ring>>{});
  r->xs.append(r);
  auto s = pt::Obj<Ring>::make(2, pt::List<pt::Obj<Ring>>{r, r});
  CHECK(pt::repr(r) == "Ring(v=1, xs=[...])");
  CHECK(pt::to_str(s) == "Ring(v=2, xs=[Ring(v=1, xs=[...]), Ring(v=1, xs=[...])])");
  CHECK(pt::repr(r) == "Ring(v=1, xs=[...])");
  r->xs = pt::List<pt::Obj<Ring>>{};  // 循環を切る（参照カウントで消えるように）
}

// 利用者の __repr__ から、repr の途中の同じ入れ物に戻る。Python の Py_ReprEnter と同じく、リストは [...]、辞書は
// {...}、集合は set(...)、タプルは (...) にする。終われば忘れる。
static void recursive_containers() {
  static_assert(!pt::detail::ReachesUser<pt::List<i64>>::value);
  static_assert(!pt::detail::ReachesUser<pt::Dict<Str, std::tuple<i64, pt::List<Str>>>>::value);
  static_assert(pt::detail::ReachesUser<pt::Dict<i64, std::tuple<i64, pt::List<pt::Obj<P>>>>>::value);
  static_assert(pt::detail::ReachesUser<pt::Set<V>>::value);
  static_assert(pt::detail::ReachesUser<pt::VTuple<pt::List<pt::Obj<P>>>>::value);
  auto l = pt::Obj<Back>::make(i64{0});
  back_list = pt::List<pt::Obj<Back>>{l};
  CHECK(pt::to_str(back_list) == "[L[...]]");
  back_list.append(l);
  CHECK(pt::to_str(pt::List<pt::List<pt::Obj<Back>>>{back_list}) == "[[L[...], L[...]]]");
  CHECK(pt::repr(l) == "L[L[...], L[...]]");
  auto d = pt::Obj<Back>::make(i64{1});
  back_dict.set(1, d);
  CHECK(pt::to_str(back_dict) == "{1: D{...}}");
  auto s = pt::Obj<Back>::make(i64{2});
  back_set.add(s);
  CHECK(pt::to_str(back_set) == "{Sset(...)}");
  auto t = pt::Obj<Back>::make(i64{3});
  back_tuple = pt::to_vtuple(pt::List<pt::Obj<Back>>{t, t});
  CHECK(pt::to_str(back_tuple) == "(T(...), T(...))");
  CHECK(pt::to_str(std::tuple{back_tuple, i64{1}}) == "((T(...), T(...)), 1)");
  CHECK(pt::detail::repr_busy.empty());
  // 循環を切る。
  back_list = pt::List<pt::Obj<Back>>{};
  back_dict = pt::Dict<i64, pt::Obj<Back>>{};
  back_set = pt::Set<pt::Obj<Back>>{};
  back_tuple = pt::VTuple<pt::Obj<Back>>{};
  // 空の入れ物は、repr の途中かどうかを見ない（Python と同じ）。
  CHECK(pt::to_str(back_list) == "[]" && pt::to_str(back_tuple) == "()");
  CHECK(pt::to_str(back_dict) == "{}" && pt::to_str(back_set) == "set()");
}

// 長さの決まったタプル（std::tuple）は値で番号がないので、repr の途中のタプルを中身で見分ける。ハンドルは同じものを
// 指すか、float はビット列（NaN も止まる）、値の構造体は pt_same。外側と内側のタプルは型ごとに数える。
static void recursive_fixed_tuples() {
  using Outer = std::tuple<std::tuple<pt::Obj<Fixed>, i64>, i64>;
  static_assert(!pt::detail::ReachesUser<std::tuple<i64, Str, pt::f64, std::tuple<bool>>>::value);
  static_assert(pt::detail::ReachesUser<std::tuple<i64, std::tuple<pt::List<pt::Obj<P>>>>>::value);
  const pt::f64 nan = std::numeric_limits<pt::f64>::quiet_NaN();
  CHECK(pt::detail::same_item(nan, nan) && !pt::detail::same_item(0.0, -0.0));
  CHECK(pt::detail::same_item(std::tuple{i64{1}, Str("a")}, std::tuple{i64{1}, Str("a")}));
  CHECK(!pt::detail::same_item(std::tuple{i64{1}, Str("a")}, std::tuple{i64{1}, Str("b")}));
  auto p = pt::Obj<P>::make(1);
  auto q = pt::Obj<P>::make(1);
  CHECK(pt::detail::same_item(p, p) && !pt::detail::same_item(p, q));
  CHECK(!pt::detail::same_item(pt::List<i64>{1}, pt::List<i64>{1}));
  W w1;
  w1.x = 1;
  w1.y = nan;
  W w2 = w1;
  CHECK(pt::detail::same_item(std::tuple{p, w1}, std::tuple{p, w2}));
  w2.x = 2;
  CHECK(!pt::detail::same_item(std::tuple{p, w1}, std::tuple{p, w2}));
  auto f = pt::Obj<Fixed>::make(i64{0});
  fixed_tuple = std::tuple{f, nan, Str("a")};
  CHECK(pt::to_str(fixed_tuple) == "(F(...), nan, 'a')");
  CHECK(pt::repr(f) == "F(F(...), nan, 'a')");
  CHECK(pt::to_str(std::tuple{f, w1}) == "(F(F(...), nan, 'a'), W(1))");
  auto g = pt::Obj<Fixed>::make(i64{1});
  fixed_nested = Outer{std::tuple{g, i64{1}}, i64{2}};
  CHECK(pt::to_str(fixed_nested) == "((G(...), 1), 2)");
  CHECK(pt::to_str(std::get<0>(fixed_nested)) == "(G((...), 2), 1)");
  CHECK((pt::detail::tuple_repr_busy<std::tuple<pt::Obj<Fixed>, pt::f64, Str>>.empty()));
  CHECK(pt::detail::tuple_repr_busy<Outer>.empty());
  // 循環を切る。
  fixed_tuple = {};
  fixed_nested = {};
}

static void keys_and_search() {
  auto a = pt::Obj<P>::make(1);
  pt::Dict<pt::Obj<P>, i64> d;
  d.set(a, 7);
  CHECK(d.get(a) == 7);
  CHECK(d.get(pt::Obj<P>::make(1)) == 7);  // 別のオブジェクトでも pt_eq が等しければ引ける
  auto q = pt::Obj<Q>::make(1);
  CHECK(pt::List<pt::Obj<Q>>{q}.count(q) == 1);
  CHECK(pt::List<pt::Obj<Q>>{q}.index(q) == 0);
  CHECK(pt::List<pt::Obj<Q>>{pt::Obj<Q>::make(1)}.count(q) == 0);
  pt::Dict<V, i64> dv;
  dv.set(mkv(4), 9);
  CHECK(dv.get(mkv(4)) == 9);
  CHECK(mkv(1) == mkv(1) && !(mkv(1) == mkv(2)));
}

static void ordering() {
  pt::List<pt::Obj<P>> xs{pt::Obj<P>::make(2), pt::Obj<P>::make(1), pt::Obj<P>::make(2), pt::Obj<P>::make(1)};
  auto first1 = xs.get(1);
  auto first2 = xs.get(0);
  xs.sort(false);
  CHECK(xs.get(0).same(first1) && xs.get(2).same(first2));  // 同じ x は元の順
  auto u = pt::Obj<Q>::make(1);
  auto w = pt::Obj<Q>::make(2);
  // pt_lt も pt_eq も偽の2つは、タプルの比べで次の要素へ進まない（Python と同じ）。
  CHECK(!(std::tuple{u, i64{1}} < std::tuple{w, i64{2}}));
  CHECK((std::tuple{u, i64{1}} < std::tuple{u, i64{2}}));
  CHECK(pt::Obj<P>::make(1) < pt::Obj<P>::make(2));
  CHECK(pt::Obj<P>::make(2) > pt::Obj<P>::make(1));
  CHECK(mkv(1) < mkv(2));
}

int main() {
  handle();
  lifetime();
  printing();
  recursive_containers();
  recursive_fixed_tuples();
  keys_and_search();
  ordering();
  if (failures != 0) {
    std::fprintf(stderr, "%d 件の CHECK が失敗しました\n", failures);
    return 1;
  }
  return 0;
}

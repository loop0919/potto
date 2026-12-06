// SPDX-License-Identifier: CC0-1.0
// コンテナ（リスト・可変長タプル）の単体テスト。tests/runtime.rs が runtime_test.cpp と同じ組み合わせで動かす。
// 期待値はすべて python3 で同じ式を計算して確かめたものである。
#include "potto.hpp"

using pt::f64;
using pt::i64;
using pt::Str;

static int failures = 0;

#define CHECK(e)                                                                              \
  do {                                                                                        \
    if (!(e)) {                                                                               \
      std::fprintf(stderr, "containers_test.cpp:%d: CHECK(%s) が失敗しました\n", __LINE__, #e); \
      ++failures;                                                                             \
    }                                                                                         \
  } while (0)

static void list_basic() {
  pt::List<i64> a{1, 2, 3};
  auto b = a;  // 共有
  b.append(4);
  CHECK(a.len() == 4 && a.get(-1) == 4 && a.get(0) == 1);
  a.set(-1, 9);
  CHECK(b.get(3) == 9);
  auto g = pt::List<pt::List<i64>>{pt::List<i64>{0}}.repeat(3);
  g.get(0).append(1);
  CHECK(pt::to_str(g) == "[[0, 1], [0, 1], [0, 1]]");
  pt::List<i64> c{5};
  c.insert(-100, 0);
  c.insert(100, 9);
  CHECK(pt::to_str(c) == "[0, 5, 9]");
  c.extend(c);
  CHECK(pt::to_str(c) == "[0, 5, 9, 0, 5, 9]" && c.count(5) == 2 && c.index(9) == 2);
  c.remove(5);
  CHECK(pt::to_str(c) == "[0, 9, 0, 5, 9]");
  CHECK(c.pop(0) == 0 && c.pop() == 9);
  CHECK(pt::to_str(c) == "[9, 0, 5]");
  c.erase(-1);
  c.reverse();
  CHECK(pt::to_str(c) == "[0, 9]");
  auto d = c.copy();
  d.append(1);
  CHECK(c.len() == 2 && d.len() == 3);
  d.repeat_in_place(2);
  CHECK(pt::to_str(d) == "[0, 9, 1, 0, 9, 1]");
  d.repeat_in_place(0);
  CHECK(d.len() == 0 && pt::List<i64>{1}.repeat(-1).len() == 0);
  // 空のリストの *= は、n が大きくてもすぐに終わる（Python の `a = []; a *= 10**18` と同じ）。
  d.repeat_in_place(i64{1} << 62);
  CHECK(d.len() == 0 && pt::List<i64>{}.repeat(i64{1} << 62).len() == 0);
  c.clear();
  CHECK(c.len() == 0 && !pt::truthy(c));
}

// コピーとムーブで作られた回数を数える要素。
struct Counted {
  static inline i64 made = 0;
  Counted() = default;
  Counted(const Counted&) { ++made; }
  Counted(Counted&&) noexcept { ++made; }
  Counted& operator=(const Counted&) = default;
  Counted& operator=(Counted&&) noexcept = default;
};

// 1要素の extend を繰り返しても、append と同じく容量を倍々に増やす。要素をコピーとムーブで作る回数は、
// 足す n 回と、容量を増やすときに移す 2n 回ほどまでで、4n 回より少ない。大きさをちょうどに reserve
// すると、毎回すべてを移すので n^2/2 回ほどになる。時間では測らない（ほかのテストと並べると揺れる）。
static void extend_loop() {
  constexpr i64 n = 10000;
  pt::List<Counted> a;
  const pt::List<Counted> one{Counted{}};
  Counted::made = 0;
  for (i64 i = 0; i < n; ++i) a.extend(one);
  CHECK(a.len() == n);
  CHECK(Counted::made < 4 * n);
  pt::List<i64> b;
  const pt::List<i64> seven{7};
  for (i64 i = 0; i < n; ++i) b.extend(seven);
  CHECK(b.len() == n && b.get(-1) == 7);
}

// sort は安定で、reverse=True は比較を逆にする（等しい要素は元の順のまま。並べてから逆にしない）。
static void list_sort() {
  pt::List<f64> z{0.0, -0.0, 0.0};
  z.sort(true);
  CHECK(pt::to_str(z) == "[0.0, -0.0, 0.0]");
  pt::List<f64> w{0.0, -0.0, 1.0};
  w.sort(true);
  CHECK(pt::to_str(w) == "[1.0, 0.0, -0.0]");
  w.sort(false);
  CHECK(pt::to_str(w) == "[0.0, -0.0, 1.0]");
  pt::List<std::tuple<i64, Str>> t{{2, "b"}, {1, "z"}, {2, "a"}};
  t.sort(false);
  CHECK(pt::to_str(t) == "[(1, 'z'), (2, 'a'), (2, 'b')]");
  pt::List<pt::List<i64>> n{pt::List<i64>{3}, pt::List<i64>{1, 2}, pt::List<i64>{}, pt::List<i64>{1}};
  n.sort(true);
  CHECK(pt::to_str(n) == "[[3], [1, 2], [1], []]");
  pt::List<Str> s{"b", "a", "c", "a"};
  s.sort(true);
  CHECK(pt::to_str(s) == "['c', 'b', 'a', 'a']");
  // 並べ替えても、要素のリストは共有したまま。
  const pt::List<i64> inner{5};
  pt::List<pt::List<i64>> g{pt::List<i64>{9}, inner};
  g.sort(false);
  inner.append(6);
  CHECK(pt::to_str(g) == "[[5, 6], [9]]");
}

static void list_compare_and_add() {
  CHECK((pt::List<i64>{1, 2} < pt::List<i64>{1, 2, 0}) && (pt::List<i64>{2} > pt::List<i64>{1, 9}));
  CHECK((pt::List<i64>{1, 2} == pt::List<i64>{1, 2}) && (pt::List<i64>{1} != pt::List<i64>{1, 1}));
  CHECK(pt::to_str(pt::List<i64>{1} + pt::List<i64>{2}) == "[1, 2]");
  CHECK((pt::List<pt::List<i64>>{pt::List<i64>{1}} == pt::List<pt::List<i64>>{pt::List<i64>{1}}));
}

static void list_repr() {
  CHECK(pt::to_str(pt::List<Str>{"a", "it's", "\n"}) == "['a', \"it's\", '\\n']");
  CHECK(pt::to_str(pt::List<f64>{0.1, 1e-05, 3.0}) == "[0.1, 1e-05, 3.0]");
  CHECK(pt::to_str(pt::List<bool>{true, false}) == "[True, False]");
  CHECK(pt::to_str(pt::List<std::tuple<i64, Str>>{{1, "a"}}) == "[(1, 'a')]");
  CHECK(pt::to_str(pt::List<i64>{}) == "[]" && !pt::truthy(pt::List<i64>{}));
  CHECK(pt::truthy(pt::List<i64>{0}));
  CHECK(pt::to_str(pt::to_vtuple(pt::List<i64>{1})) == "(1,)" && pt::to_str(pt::to_vtuple(pt::List<i64>{})) == "()");
  CHECK(pt::to_str(pt::to_vtuple(pt::List<i64>{1, 2})) == "(1, 2)");
  CHECK(pt::to_str(std::make_tuple(pt::List<i64>{1}, pt::to_vtuple(pt::List<Str>{"x"}))) == "([1], ('x',))");
  CHECK(pt::repr(pt::List<Str>{"a"}) == "['a']" && pt::repr(Str("a")) == "'a'" && pt::repr(i64{3}) == "3");
  CHECK(pt::repr(1.5) == "1.5" && pt::repr(true) == "True" && pt::repr(pt::None{}) == "None");
  CHECK(pt::repr(std::make_tuple(i64{1}, Str("s"))) == "(1, 's')");
}

static void list_bool_reference() {
  pt::List<bool> f{false, true};
  const bool& r = f.get(1);  // vector<bool> では参照を返せない
  CHECK(r && &r == &f.get(1));
  f.set(1, false);
  CHECK(!r);
}

static void vtuple() {
  pt::List<i64> l{1, 2};
  auto t = pt::to_vtuple(l);
  l.append(3);
  CHECK(t.len() == 2 && t.get(-1) == 2);  // 複製である
  CHECK(t == pt::to_vtuple(pt::List<i64>{1, 2}) && t < pt::to_vtuple(l));
  CHECK(pt::to_str(t + t) == "(1, 2, 1, 2)");
  CHECK(pt::truthy(t) && !pt::truthy(pt::to_vtuple(pt::List<i64>{})));
  auto [p, q] = pt::unpack<2>(t);
  CHECK(p == 1 && q == 2);
}

static void iteration() {
  pt::List<i64> d{0};  // for x in d: if x < 3: d.append(x + 1)
  auto it = pt::iter(d);
  i64 x;
  while (it.next(x))
    if (x < 3) d.append(x + 1);
  CHECK(pt::to_str(d) == "[0, 1, 2, 3]");
  Str s;
  auto si = pt::iter(Str("ab"));
  Str ch;
  while (si.next(ch)) s += ch + ".";
  CHECK(s == "a.b.");
  i64 sum = 0;
  auto vi = pt::iter(pt::to_vtuple(pt::List<i64>{4, 5}));
  while (vi.next(x)) sum += x;
  CHECK(sum == 9);
  // 回している途中で短くなっても、いまの長さと比べる。
  pt::List<i64> e{1, 2, 3, 4};
  auto ei = pt::iter(e);
  i64 seen = 0;
  while (ei.next(x)) {
    ++seen;
    if (x == 1) e.pop();
  }
  CHECK(seen == 3);
}

static void dict_basic() {
  pt::Dict<Str, i64> d{{"b", 1}, {"a", 2}};
  d.set("b", 3);
  d.set("c", 4);
  CHECK(pt::to_str(d) == "{'b': 3, 'a': 2, 'c': 4}");  // 上書きは順を変えない
  d.erase("b");
  d.set("b", 5);
  CHECK(pt::to_str(d) == "{'a': 2, 'c': 4, 'b': 5}");  // 消して入れ直すと最後
  CHECK(d.get_or("z", 7) == 7 && d.pop_or("z", 8) == 8 && d.setdefault("a", 9) == 2);
  CHECK(d.setdefault("n", 6) == 6 && d.pop("n") == 6 && !d.contains("n") && d.len() == 3);
  auto e = d;  // 共有
  e.set("q", 1);
  CHECK(d.len() == 4);
  auto c = d.copy();
  c.clear();
  CHECK(d.len() == 4 && c.len() == 0 && pt::to_str(c) == "{}" && !pt::truthy(c) && pt::truthy(d));
  pt::Dict<i64, i64> big;
  for (i64 i = 0; i < 100000; ++i) {
    big.set(i, i);
    if (i % 2) big.erase(i - 1);
  }
  CHECK(big.len() == 50000 && big.get(99999) == 99999 && !big.contains(0));
  CHECK((pt::Dict<i64, i64>{{1, 2}, {3, 4}} == pt::Dict<i64, i64>{{3, 4}, {1, 2}}));
  CHECK(!(pt::Dict<i64, i64>{{1, 2}} == pt::Dict<i64, i64>{{1, 3}}));
  CHECK(pt::to_str(pt::Dict<std::tuple<i64, Str>, bool>{{{1, "a"}, true}}) == "{(1, 'a'): True}");
  CHECK(pt::to_str(pt::Dict<i64, pt::List<i64>>{}) == "{}");
  CHECK(pt::to_str(pt::Dict<i64, Str>{{1, "x"}}) == "{1: 'x'}");
}

static void dict_churn() {
  // 入れて消すことを繰り返しても、順と中身が保たれる。
  pt::Dict<i64, i64> d;
  std::vector<i64> order;
  for (i64 r = 0; r < 20; ++r) {
    for (i64 i = 0; i < 1000; ++i) d.set(r * 1000 + i, i);
    for (i64 i = 0; i < 1000; i += 3) d.erase(r * 1000 + i);
  }
  auto it = pt::iter(d);
  i64 k, prev = -1, n = 0;
  while (it.next(k)) {
    CHECK(k > prev && k % 1000 % 3 != 0);
    prev = k;
    ++n;
  }
  CHECK(n == d.len() && n == 20 * 666);
  auto vs = pt::dict_values(pt::Dict<i64, Str>{{1, "x"}, {2, "y"}});
  Str v;
  CHECK(vs.next(v) && v == "x" && vs.next(v) && v == "y" && !vs.next(v));
}

static void dict_items() {
  auto it = pt::dict_items(pt::Dict<i64, Str>{{1, "x"}});
  std::tuple<i64, Str> kv;
  CHECK(it.next(kv) && (kv == std::tuple<i64, Str>{1, "x"}) && !it.next(kv));
  pt::Dict<pt::VTuple<i64>, i64> d;
  d.set(pt::to_vtuple(pt::List<i64>{1, 2}), 5);
  CHECK(d.get(pt::to_vtuple(pt::List<i64>{1, 2})) == 5 && !d.contains(pt::to_vtuple(pt::List<i64>{2, 1})));
  pt::Dict<i64, pt::List<i64>> g;
  g.setdefault(1, pt::List<i64>{}).append(4);
  g.get(1).append(5);
  CHECK(pt::to_str(g) == "{1: [4, 5]}");
}

static void set_basic() {
  pt::Set<i64> s{3, 1};
  s.add(2);
  s.add(1);
  CHECK(pt::to_str(s) == "{3, 1, 2}");
  pt::Set<i64> t{5, 2, 7};
  CHECK(pt::to_str(pt::Set<i64>{2} | t) == "{2, 5, 7}" && pt::to_str(t & pt::Set<i64>{7, 5}) == "{5, 7}");
  CHECK(pt::to_str(t - pt::Set<i64>{2}) == "{5, 7}" && pt::to_str(t ^ pt::Set<i64>{7, 9}) == "{5, 2, 9}");
  CHECK(pt::to_str(pt::Set<i64>{}) == "set()" && (pt::Set<i64>{1, 2} == pt::Set<i64>{2, 1}));
  CHECK(!(pt::Set<i64>{1, 2} == pt::Set<i64>{1, 3}) && !pt::truthy(pt::Set<i64>{}) && pt::truthy(t));
  t.remove(2);
  t.discard(2);
  t.discard(5);
  CHECK(pt::to_str(t) == "{7}" && t.len() == 1 && t.contains(7) && !t.contains(5));
  auto u = s.copy();
  u.clear();
  CHECK(s.len() == 3 && u.len() == 0);
  auto w = s;
  w.add(9);
  CHECK(s.len() == 4);
}

static void set_update() {
  pt::Set<i64> a{1, 2, 3, 4};
  a.update_or(pt::Set<i64>{4, 5});
  CHECK(pt::to_str(a) == "{1, 2, 3, 4, 5}");
  a.update_and(pt::Set<i64>{5, 3, 9});
  CHECK(pt::to_str(a) == "{3, 5}");
  a.update_sub(pt::Set<i64>{3});
  CHECK(pt::to_str(a) == "{5}");
  a.update_xor(pt::Set<i64>{5, 6});
  CHECK(pt::to_str(a) == "{6}");
  a.update_or(a);
  a.update_and(a);
  CHECK(pt::to_str(a) == "{6}");
  a.update_xor(a);
  CHECK(a.len() == 0);
  pt::Set<Str> s{"a", "b"};
  CHECK(pt::to_str(s) == "{'a', 'b'}");
  pt::Set<std::tuple<i64, i64>> p{{1, 2}, {1, 2}, {2, 1}};
  CHECK(p.len() == 2 && p.contains({2, 1}));
  auto it = pt::iter(p);
  std::tuple<i64, i64> x;
  CHECK(it.next(x) && (x == std::tuple<i64, i64>{1, 2}) && it.next(x) && !it.next(x));
}

static void copy_after_removal() {
  pt::Dict<i64, pt::List<i64>> d{{1, {1}}, {2, {2}}, {3, {3}}};
  d.pop(1);
  auto c = d.copy();
  c.get(2).append(7);  // 値のリストは共有する
  CHECK(pt::to_str(c) == "{2: [2, 7], 3: [3]}" && pt::to_str(d) == "{2: [2, 7], 3: [3]}");
  c.set(1, pt::List<i64>{});
  CHECK(c.len() == 3 && d.len() == 2);
  pt::Dict<i64, pt::Dict<i64, i64>> dd{{1, {{1, 1}}}, {2, {{2, 2}}}};
  dd.erase(1);
  CHECK(pt::to_str(dd.copy()) == "{2: {2: 2}}");
  pt::Dict<i64, pt::Set<i64>> ds{{1, {1}}, {2, {2}}};
  ds.erase(2);
  CHECK(pt::to_str(ds.copy()) == "{1: {1}}");
  pt::Dict<i64, pt::VTuple<i64>> dv;
  dv.set(1, pt::to_vtuple(pt::List<i64>{4}));
  dv.set(2, pt::to_vtuple(pt::List<i64>{5}));
  dv.pop(1);
  CHECK(pt::to_str(dv.copy()) == "{2: (5,)}");
  pt::Set<std::tuple<i64, i64>> st{{1, 2}, {2, 1}, {3, 3}};
  st.remove({2, 1});
  auto sc = st.copy();
  CHECK(pt::to_str(sc) == "{(1, 2), (3, 3)}" && sc == st);
  sc.add({9, 9});
  CHECK(st.len() == 2 && sc.len() == 3);
  // 消した要素の後に増やしても落ちない
  for (i64 i = 10; i < 200; ++i) d.set(i, pt::List<i64>{i});
  CHECK(d.len() == 192);
}

static void unpack() {
  auto [p, q] = pt::unpack<2>(pt::List<i64>{7, 8});
  CHECK(p == 7 && q == 8);
}

// input: の [T; n]。要素を読む関数を、ちょうど n 回、順に呼ぶ。n が 0 以下なら呼ばずに空。
static void read_list() {
  i64 calls = 0;
  auto next = [&calls] { return calls++; };
  const auto a = pt::read_list(3, next);
  CHECK(pt::to_str(a) == "[0, 1, 2]" && calls == 3);
  CHECK(pt::read_list(0, next).len() == 0 && pt::read_list(-5, next).len() == 0 && calls == 3);
  // 先に取る領域の上限より多い数も読める。
  const auto big = pt::read_list(pt::detail::read_list_reserve + 3, next);
  CHECK(big.len() == pt::detail::read_list_reserve + 3 && big.get(-1) == calls - 1);
  calls = 0;
  const auto g = pt::read_list(2, [&] { return pt::read_list(2, [&] { return std::tuple<i64, Str>{calls++, "x"}; }); });
  CHECK(pt::to_str(g) == "[[(0, 'x'), (1, 'x')], [(2, 'x'), (3, 'x')]]");
}

// 繰り返しの要素を str() で空白区切りにつなぐ。
template <class It>
static Str joined(It&& it) {
  Str s;
  pt::for_each(it, [&s](const auto& x) {
    if (!s.empty()) s += ' ';
    s += pt::to_str(x);
    return true;
  });
  return s;
}

// 何回 next を呼ばれたかを数える繰り返し（0, 1, ..., n - 1）。
struct Counting {
  using value_type = i64;
  i64 n;
  i64* calls;
  i64 i = 0;
  bool next(i64& out) {
    ++*calls;
    if (i >= n) return false;
    out = i++;
    return true;
  }
};

static void ranges() {
  constexpr i64 max = std::numeric_limits<i64>::max();
  constexpr i64 min = std::numeric_limits<i64>::min();
  CHECK(joined(pt::range_iter(5, -1, -2)) == "5 3 1");
  CHECK(joined(pt::reversed_range(0, 5, 2)) == "4 2 0");
  CHECK(joined(pt::range_iter(1, 3, 1, true)) == "1 2 3");
  CHECK(joined(pt::range_iter(3, 1, -1, true)) == "3 2 1");
  CHECK(joined(pt::range_iter(1, 0, 1, true)).empty() && joined(pt::range_iter(5, 5, 1)).empty());
  CHECK(joined(pt::reversed_range(1, 3, 1, true)) == "3 2 1");
  CHECK(joined(pt::reversed_range(0, 10, 3)) == "9 6 3 0");
  CHECK(joined(pt::reversed_range(10, 0, -4)) == "2 6 10");
  CHECK(joined(pt::reversed_range(5, 0, 1)).empty());
  // 64 ビットの端でもあふれない。
  CHECK(joined(pt::range_iter(max - 1, max, 1, true)) == "9223372036854775806 9223372036854775807");
  CHECK(joined(pt::range_iter(min + 1, min, -1, true)) == "-9223372036854775807 -9223372036854775808");
  CHECK(joined(pt::range_iter(0, max, max / 2 + 1, true)) == "0 4611686018427387904");
  CHECK(joined(pt::reversed_range(min, max, max)) == "9223372036854775806 -1 -9223372036854775808");
  CHECK(joined(pt::reversed_range(max, min, min)) == "-1 9223372036854775807");
  // in は数で決める（要素を回さない）。
  CHECK(pt::range_iter(1, 10, 3).contains(7) && !pt::range_iter(1, 10, 3).contains(8));
  CHECK(!pt::range_iter(1, 10, 3).contains(10) && !pt::range_iter(1, 10, 3).contains(-2));
  CHECK(pt::range_iter(10, 0, -3).contains(1) && !pt::range_iter(10, 0, -3).contains(0));
  CHECK(!pt::range_iter(10, 0, -3).contains(13) && !pt::range_iter(10, 0, -3).contains(5));
  CHECK(pt::range_iter(0, 9, 3, true).contains(9) && !pt::range_iter(0, 9, 3).contains(9));
  CHECK(pt::range_iter(1, 1000000000000000000, 1).contains(100000000000000000));
  CHECK(pt::range_iter(min, max, 1, true).contains(max) && pt::range_iter(min, max, 1, true).contains(min));
  CHECK(!pt::range_iter(min, max, 1).contains(max) && !pt::range_iter(5, 1, 1).contains(3));
  CHECK(pt::reversed_range(0, 10, 3).contains(9) && !pt::reversed_range(0, 10, 3).contains(10));
}

static void iter_parts() {
  CHECK(joined(pt::enumerate_iter(pt::iter(Str("ab")), 1)) == "(1, 'a') (2, 'b')");
  CHECK(joined(pt::enumerate_iter(pt::iter(pt::List<i64>{}), 0)).empty());
  CHECK(joined(pt::zip_iter(pt::iter(pt::List<i64>{1, 2, 3}), pt::iter(Str("ab")))) == "(1, 'a') (2, 'b')");
  CHECK(joined(pt::zip_iter(pt::range_iter(0, 2, 1))) == "(0,) (1,)");
  // zip は、先の繰り返しが終わったら、後の繰り返しを進めない（Python と同じ）。
  i64 calls = 0;
  CHECK(joined(pt::zip_iter(pt::range_iter(0, 1, 1), Counting{5, &calls})) == "(0, 0)");
  CHECK(calls == 1);
  // reversed は、毎回いまの長さを見る。足した要素は出さず、短くなれば止まる。
  pt::List<i64> a{1, 2, 3};
  auto r = pt::reversed(a);
  i64 x = 0;
  CHECK(r.next(x) && x == 3);
  a.pop();
  a.pop();
  CHECK(!r.next(x));
  pt::List<i64> b{1, 2};
  auto rb = pt::reversed(b);
  b.append(9);
  CHECK(joined(rb) == "2 1");
  CHECK(joined(pt::reversed(Str("abc"))) == "c b a");
  CHECK(joined(pt::reversed(pt::to_vtuple(pt::List<i64>{4, 5}))) == "5 4");
  CHECK(joined(pt::tuple_iter<i64>(std::tuple<i64, i64>{7, 8})) == "7 8");
  CHECK(joined(pt::tuple_iter<i64>(std::tuple<>{})).empty());
}

static void iter_consumers() {
  CHECK(pt::to_str(pt::sorted(pt::iter(pt::List<f64>{0.0, -0.0, 0.0}), true)) == "[0.0, -0.0, 0.0]");
  CHECK(pt::to_str(pt::sorted(pt::iter(Str("cab")), false)) == "['a', 'b', 'c']");
  CHECK(pt::to_str(pt::to_list(pt::range_iter(0, 3, 1))) == "[0, 1, 2]");
  CHECK(pt::to_str(pt::to_vtuple(pt::iter(Str("a")))) == "('a',)");
  CHECK(pt::to_str(pt::to_vtuple(pt::List<i64>{1, 2})) == "(1, 2)");
  CHECK(pt::to_str(pt::to_set(pt::iter(pt::List<i64>{3, 1, 3, 2}))) == "{3, 1, 2}");
  auto d = pt::to_dict(pt::zip_iter(pt::iter(Str("aba")), pt::range_iter(0, 3, 1)));
  CHECK(pt::to_str(d) == "{'a': 2, 'b': 1}");
  CHECK(pt::sum_int(pt::iter(pt::List<bool>{true, true, false})) == 2);
  CHECK(pt::sum_int(pt::range_iter(1, 101, 1)) == 5050);
  // float の和は Python 3.12 からの補正つきの足し算と同じ。
  CHECK(pt::to_str(pt::sum_float(pt::iter(pt::List<f64>{0.1, 0.1, 0.1, 0.1, 0.1, 0.1, 0.1, 0.1, 0.1, 0.1}))) == "1.0");
  CHECK(pt::to_str(pt::sum_float(pt::iter(pt::List<f64>{1e100, 1.0, -1e100}))) == "1.0");
  CHECK(pt::to_str(pt::sum_float(pt::iter(pt::List<f64>{-0.0}))) == "0.0");
  const f64 inf = std::numeric_limits<f64>::infinity();
  CHECK(pt::to_str(pt::sum_float(pt::iter(pt::List<f64>{inf, 1.0}))) == "inf");
  CHECK(pt::to_str(pt::sum_float(pt::iter(pt::List<f64>{1.0, inf, -inf}))) == "nan");
  CHECK(pt::to_str(pt::sum_float(pt::iter(pt::List<f64>{}))) == "0.0");
  // 同じ値なら最初のもの。
  CHECK(pt::to_str(pt::min_of(pt::iter(pt::List<f64>{0.0, -0.0}))) == "0.0");
  CHECK(pt::to_str(pt::max_of(pt::iter(pt::List<f64>{-0.0, 0.0}))) == "-0.0");
  CHECK(pt::min_of(pt::iter(Str("hello"))) == "e" && pt::max_of(pt::range_iter(3, 0, -1)) == 3);
  using P = std::tuple<i64, Str>;
  CHECK(pt::to_str(pt::min_of(pt::iter(pt::List<P>{{2, "a"}, {1, "b"}, {1, "a"}}))) == "(1, 'a')");
  CHECK(!pt::any(pt::iter(pt::List<i64>{})) && pt::all(pt::iter(pt::List<i64>{})));
  CHECK(pt::any(pt::iter(pt::List<Str>{"", "x"})) && !pt::all(pt::iter(pt::List<Str>{"", "x"})));
  // any・all は、決まったところで止まる。
  i64 calls = 0;
  CHECK(pt::any(Counting{5, &calls}) && calls == 2);
  calls = 0;
  CHECK(!pt::all(Counting{5, &calls}) && calls == 1);
  auto [p, q] = pt::unpack_iter<2>(pt::reversed(pt::List<i64>{1, 2}));
  CHECK(p == 2 && q == 1);
}

// ジェネレータ式（pt::gen）。fn(yield) が要素ごとに yield(x) を呼び、yield が false を返したら止める。受け取る関数は
// どれもジェネレータ式を受け取り、any・all は答えが決まったら止める（残りの要素を作らない）。
static void generators() {
  i64 made = 0;
  // 1 から n までを作るジェネレータ式。作った要素の数を made に数える。
  auto upto = [&made](i64 n) {
    return pt::gen<i64>([&made, n](auto&& yield) {
      for (i64 i = 1; i <= n; ++i) {
        ++made;
        if (!yield(i)) return;
      }
    });
  };
  CHECK(pt::sum_int(upto(4)) == 10 && made == 4);
  made = 0;
  CHECK(pt::to_str(pt::to_list(upto(3))) == "[1, 2, 3]" && made == 3);
  CHECK(pt::to_str(pt::to_vtuple(upto(2))) == "(1, 2)");
  CHECK(pt::to_str(pt::to_list(upto(0))) == "[]");
  CHECK(pt::min_of(upto(3)) == 1 && pt::max_of(upto(3)) == 3);
  CHECK(pt::min_by(upto(3), [](i64 x) { return -x; }) == 3 && pt::max_by(upto(3), [](i64 x) { return x % 2; }) == 1);
  CHECK(pt::to_str(pt::sorted(upto(3), true)) == "[3, 2, 1]");
  CHECK(pt::to_str(pt::sorted_by(upto(4), [](i64 x) { return x % 2; }, false)) == "[2, 4, 1, 3]");
  auto squares = pt::gen<f64>([](auto&& yield) {
    for (f64 x : {0.1, 0.1, 0.1}) {
      if (!yield(x)) return;
    }
  });
  CHECK(pt::to_str(pt::sum_float(squares)) == "0.30000000000000004");
  auto words = pt::gen<Str>([](auto&& yield) {
    for (const char* w : {"b", "a", "b"}) {
      if (!yield(Str(w))) return;
    }
  });
  CHECK(pt::str_join("-", words) == "b-a-b");
  CHECK(pt::to_str(pt::to_set(pt::gen<Str>([](auto&& yield) {
          for (const char* w : {"b", "a", "b"}) {
            if (!yield(Str(w))) return;
          }
        }))) == "{'b', 'a'}");
  using P = std::tuple<i64, Str>;
  auto pairs = pt::gen<P>([](auto&& yield) {
    if (!yield(P{1, "x"})) return;
    if (!yield(P{1, "y"})) return;
  });
  CHECK(pt::to_str(pt::to_dict(pairs)) == "{1: 'y'}");
  // any・all は答えが決まったら止める。
  made = 0;
  auto at_least = [&made](i64 n, i64 k) {
    return pt::gen<bool>([&made, n, k](auto&& yield) {
      for (i64 i = 1; i <= n; ++i) {
        ++made;
        if (!yield(i >= k)) return;
      }
    });
  };
  CHECK(pt::any(at_least(5, 2)) && made == 2);
  made = 0;
  CHECK(!pt::all(at_least(5, 2)) && made == 1);
  made = 0;
  CHECK(!pt::any(at_least(3, 9)) && made == 3);
  // for_each も、f が false を返したら止める。
  made = 0;
  i64 last = 0;
  auto g = upto(10);
  pt::for_each(g, [&last](i64 x) {
    last = x;
    return x < 3;
  });
  CHECK(last == 3 && made == 3);
  // a.extend(ジェネレータ式) は、要素を作るたびに足す（作る式は足した後の a を読む）。
  pt::List<i64> a{7};
  pt::extend(a, pt::gen<i64>([&a](auto&& yield) {
               for (int i = 0; i < 3; ++i) {
                 if (!yield(a.len())) return;
               }
             }));
  CHECK(pt::to_str(a) == "[7, 1, 2, 3]");
}

// 関数を受け取る部品（map・filter・key=）。
static void function_parts() {
  // map は繰り返しから順に1つずつ取り出して f に渡す。どれかが終わったら、その後の繰り返しは進めずに終わる。
  CHECK(joined(pt::map_iter([](i64 a, Str b) { return pt::to_str(a) + b; }, pt::range_iter(0, 3, 1), pt::iter(Str("xy")))) ==
        "0x 1y");
  i64 calls = 0;
  CHECK(joined(pt::map_iter([](i64 a, i64 b) { return a * 10 + b; }, pt::range_iter(1, 2, 1), Counting{5, &calls})) == "10");
  CHECK(calls == 1);
  // map と filter は、取り出すたびに f を呼ぶ（先に全部は呼ばない）。
  std::vector<i64> seen;
  auto m = pt::map_iter(
      [&seen](i64 x) {
        seen.push_back(x);
        return x * x;
      },
      pt::iter(pt::List<i64>{1, 2, 3}));
  i64 x = 0;
  CHECK(m.next(x) && x == 1 && seen == std::vector<i64>{1});
  CHECK(m.next(x) && x == 4 && seen == (std::vector<i64>{1, 2}));
  CHECK(joined(pt::filter_iter([](i64 v) { return v % 2; }, pt::range_iter(0, 6, 1))) == "1 3 5");
  CHECK(joined(pt::filter_iter([](const Str& v) { return v; }, pt::iter(pt::List<Str>{"", "a", "", "b"}))) == "a b");
  // key は要素ごとに先頭から1回ずつ呼んでから並べる。同じ key の要素は元の順（reverse でも）。
  seen.clear();
  pt::List<i64> a{3, 1, 2, 1, 0};
  pt::sort_by(
      a,
      [&seen](i64 v) {
        seen.push_back(v);
        return v % 2;
      },
      false);
  CHECK(seen == (std::vector<i64>{3, 1, 2, 1, 0}));
  CHECK(pt::to_str(a) == "[2, 0, 3, 1, 1]");
  seen.clear();
  pt::List<i64> b{3, 1, 2, 1, 0};
  pt::sort_by(
      b,
      [&seen](i64 v) {
        seen.push_back(v);
        return v % 2;
      },
      true);
  CHECK(seen.size() == 5 && pt::to_str(b) == "[3, 1, 1, 2, 0]");
  // key を呼ぶ間、リストは空に見える（Python と同じ）。
  pt::List<i64> c{3, 1, 2};
  std::vector<i64> lens;
  pt::sort_by(
      c,
      [&](i64 v) {
        lens.push_back(c.len());
        return v;
      },
      false);
  CHECK(pt::to_str(c) == "[1, 2, 3]" && lens == (std::vector<i64>{0, 0, 0}));
  CHECK(pt::to_str(pt::sorted_by(pt::iter(Str("bca")), [](Str s) { return s; }, true)) == "['c', 'b', 'a']");
  using P = std::tuple<i64, Str>;
  CHECK(pt::to_str(pt::sorted_by(pt::iter(pt::List<P>{{2, "a"}, {1, "b"}, {2, "c"}}), [](P p) { return std::get<0>(p); },
                                 false)) == "[(1, 'b'), (2, 'a'), (2, 'c')]");
  // min・max の key は、同じ値なら最初のもの。key は1回ずつ。
  seen.clear();
  auto key = [&seen](i64 v) {
    seen.push_back(v);
    return pt::iabs(v);
  };
  CHECK(pt::min_by(pt::iter(pt::List<i64>{3, -1, 1, -3}), key) == -1);
  CHECK(seen == (std::vector<i64>{3, -1, 1, -3}));
  CHECK(pt::max_by(pt::iter(pt::List<i64>{3, -1, 1, -3}), key) == 3);
  CHECK(pt::max_by(pt::ArrayIter<i64, 2>(std::array<i64, 2>{-2, 2}), key) == -2);
  // 分解は、数を確かめるのに要素を1つ多く取り出すだけ（残りは取り出さない）。
  calls = 0;
  auto [p, q] = pt::unpack_iter<2>(Counting{2, &calls});
  CHECK(p == 0 && q == 1 && calls == 3);
}

// 可変長タプルを辞書のキーと集合の要素にする。
static void vtuple_keys() {
  pt::Dict<pt::VTuple<i64>, i64> d;
  d.set(pt::to_vtuple(pt::List<i64>{1, 2}), 5);
  d.set(pt::to_vtuple(pt::List<i64>{}), 6);
  CHECK(d.get(pt::to_vtuple(pt::range_iter(1, 3, 1))) == 5 && d.contains(pt::to_vtuple(pt::List<i64>{})));
  CHECK(!d.contains(pt::to_vtuple(pt::List<i64>{2, 1})));
  pt::Set<pt::VTuple<Str>> s{pt::to_vtuple(pt::iter(Str("ab")))};
  s.add(pt::to_vtuple(pt::List<Str>{"a", "b"}));
  CHECK(s.len() == 1 && pt::to_str(s) == "{('a', 'b')}");
}

static void slices() {
  using R = pt::SliceRange;
  auto eq = [](R a, R b) { return a.start == b.start && a.step == b.step && a.count == b.count; };
  CHECK(eq(pt::slice_range(5, {}, {}, -1), R{4, -1, 5}));
  CHECK(eq(pt::slice_range(5, -100, 100, 2), R{0, 2, 3}));
  CHECK(eq(pt::slice_range(3, 5, 1, -1), R{2, -1, 1}));
  CHECK(pt::slice_range(3, 2, 2, {}).count == 0);
  CHECK(pt::slice_range(0, {}, {}, {}).count == 0);
  // 端が極端でもあふれない。
  const i64 big = 1000000000000000000;
  CHECK(eq(pt::slice_range(5, -big, big, {}), R{0, 1, 5}));
  CHECK(eq(pt::slice_range(5, big, -big, -1), R{4, -1, 5}));
  CHECK(pt::slice_range(5, {}, {}, std::numeric_limits<i64>::min()).count == 1);
  CHECK(pt::slice_range(5, {}, {}, std::numeric_limits<i64>::max()).count == 1);
  pt::List<i64> a{0, 1, 2, 3, 4};
  CHECK(pt::to_str(a.slice({}, {}, -1)) == "[4, 3, 2, 1, 0]");
  CHECK(pt::to_str(a.slice(1, 4, {})) == "[1, 2, 3]");
  CHECK(pt::to_str(a.slice(-2, {}, {})) == "[3, 4]");
  CHECK(pt::to_str(a.slice({}, {}, 2)) == "[0, 2, 4]");
  CHECK(pt::to_str(a.slice(4, 0, -2)) == "[4, 2]");
  pt::List<i64> b = a.slice({}, {}, {});
  b.set(0, 9);
  CHECK(a.get(0) == 0 && b.get(0) == 9);
  pt::List<pt::List<i64>> g{pt::List<i64>{1}};
  pt::List<pt::List<i64>> h = g.slice({}, {}, {});
  h.get(0).append(2);
  CHECK(pt::to_str(g) == "[[1, 2]]");
  CHECK(pt::to_str(pt::to_vtuple(a).slice({}, 2, {})) == "(0, 1)");
  CHECK(pt::str_slice("abcde", {}, {}, -1) == "edcba");
  CHECK(pt::str_slice("abcde", 1, 3, {}) == "bc");
  CHECK(pt::str_slice("abcde", 9, {}, {}) == "");
  CHECK(pt::str_slice("abcde", {}, {}, 2) == "ace");
}

// 文字列のメソッド。期待値は python3 の同じ式の結果。
static void str_methods() {
  using pt::Str;
  CHECK(pt::to_str(pt::str_split("  a  b ")) == "['a', 'b']");
  CHECK(pt::to_str(pt::str_split("")) == "[]");
  CHECK(pt::to_str(pt::str_split("\t\x0b\x1c\x1f \n")) == "[]");
  CHECK(pt::to_str(pt::str_split("a,,b", ",")) == "['a', '', 'b']");
  CHECK(pt::to_str(pt::str_split("", ",")) == "['']");
  CHECK(pt::to_str(pt::str_split("a--b--", "--")) == "['a', 'b', '']");
  CHECK(pt::to_str(pt::str_split("aaa", "aa")) == "['', 'a']");
  CHECK(pt::str_strip("xxaxx", "x") == "a" && pt::str_lstrip("xxaxx", "x") == "axx" && pt::str_rstrip("xxaxx", "x") == "xxa");
  CHECK(pt::str_strip("  a b \n") == "a b" && pt::str_strip("   ") == "" && pt::str_lstrip(" a ") == "a ");
  CHECK(pt::str_rstrip(" a ") == " a" && pt::str_strip("abcba", "ab") == "c" && pt::str_strip("abc", "") == "abc");
  CHECK(pt::str_find("abcabc", "c") == 2 && pt::str_find("abcabc", "z") == -1 && pt::str_find("abc", "") == 0);
  CHECK(pt::str_rfind("abcabc", "c") == 5 && pt::str_rfind("abcabc", "z") == -1 && pt::str_rfind("abc", "") == 3);
  CHECK(pt::str_index_of("abcabc", "c") == 2);
  CHECK(pt::str_count("aaaa", "aa") == 2 && pt::str_count("ab", "") == 3 && pt::str_count("", "") == 1);
  CHECK(pt::str_count("abc", "abcd") == 0 && pt::str_count("hello", "o") == 1);
  CHECK(pt::str_replace("aXbXc", "X", "-") == "a-b-c" && pt::str_replace("aXbXc", "X", "-", 1) == "a-bXc");
  CHECK(pt::str_replace("aXbXc", "X", "-", 0) == "aXbXc" && pt::str_replace("aXbXc", "X", "-", -5) == "a-b-c");
  CHECK(pt::str_replace("abc", "", "-") == "-a-b-c-" && pt::str_replace("abc", "", "-", 2) == "-a-bc");
  CHECK(pt::str_replace("", "", "-") == "-" && pt::str_replace("aaa", "aa", "b") == "ba");
  CHECK(pt::str_replace("abab", "ab", "") == "" && pt::str_replace("abc", "", "-", 0) == "abc");
  CHECK(pt::str_startswith("abc", "ab") && !pt::str_startswith("abc", "bc") && pt::str_startswith("abc", ""));
  CHECK(pt::str_endswith("abc", "bc") && !pt::str_endswith("abc", "ab") && !pt::str_endswith("", "a"));
  CHECK(pt::str_startswith("a", "ab") == false && pt::str_endswith("a", "ba") == false);
  CHECK(pt::str_zfill("-42", 5) == "-0042" && pt::str_zfill("+7", 4) == "+007" && pt::str_zfill("42", 1) == "42");
  CHECK(pt::str_zfill("", 3) == "000" && pt::str_zfill("-", 3) == "-00" && pt::str_zfill("5", -1) == "5");
  CHECK(pt::str_ljust("ab", 5) == "ab   " && pt::str_ljust("ab", 5, "*") == "ab***" && pt::str_rjust("ab", 5, "*") == "***ab");
  CHECK(pt::str_ljust("ab", 1, "*") == "ab" && pt::str_rjust("ab", -2) == "ab");
  CHECK(pt::str_center("ab", 5, "*") == "**ab*" && pt::str_center("ab", 6, "*") == "**ab**");
  CHECK(pt::str_center("abc", 4, "*") == "abc*" && pt::str_center("ab", 7, "-") == "---ab--");
  CHECK(pt::str_center("a", 2, "*") == "a*" && pt::str_center("ab", -3, "*") == "ab" && pt::str_center("x", 4) == " x  ");
  CHECK(!pt::str_isdigit("") && pt::str_isdigit("123") && !pt::str_isdigit("12a"));
  CHECK(!pt::str_isalpha("") && pt::str_isalpha("abC") && !pt::str_isalpha("ab1"));
  CHECK(pt::str_isupper("A1") && !pt::str_isupper("a1") && !pt::str_isupper("1") && !pt::str_isupper("") && !pt::str_isupper("Ab"));
  CHECK(pt::str_islower("a1") && !pt::str_islower("A1") && !pt::str_islower("1") && !pt::str_islower("") && !pt::str_islower("aB"));
  CHECK(pt::str_upper("Hello, World 12") == "HELLO, WORLD 12" && pt::str_lower("Hello, World 12") == "hello, world 12");
  // ASCII 以外のバイトは変えない。
  CHECK(pt::str_upper("\xc3\xa9z") == "\xc3\xa9Z" && !pt::str_isalpha("\xc3\xa9"));
  CHECK(pt::str_join(",", pt::iter(pt::List<Str>{"a", "b", "c"})) == "a,b,c");
  CHECK(pt::str_join(",", pt::iter(pt::List<Str>{})) == "" && pt::str_join(",", pt::iter(pt::List<Str>{"x"})) == "x");
  CHECK(pt::str_join("+", pt::iter(Str("hey"))) == "h+e+y" && pt::str_join("", pt::reversed(Str("abc"))) == "cba");
  CHECK(pt::bin(10) == "0b1010" && pt::bin(-5) == "-0b101" && pt::bin(0) == "0b0" && pt::bin(-1) == "-0b1");
  // 負の端の値でも、符号を反転するときにあふれない。
  CHECK(pt::bin(std::numeric_limits<i64>::min()) == "-0b1" + Str(63, '0'));
  CHECK(pt::bin(std::numeric_limits<i64>::max()) == "0b" + Str(63, '1'));
  // maxsplit。残りは後ろの空白も含めて1つの要素。
  CHECK(pt::to_str(pt::str_split_ws("  a b  c ", 1)) == "['a', 'b  c ']");
  CHECK(pt::to_str(pt::str_split_ws("  a b  c ", 0)) == "['a b  c ']");
  CHECK(pt::to_str(pt::str_split_ws("  a b  c ", -1)) == "['a', 'b', 'c']");
  CHECK(pt::to_str(pt::str_split_ws(" a ", 1)) == "['a']" && pt::to_str(pt::str_split_ws("   ", 1)) == "[]");
  CHECK(pt::to_str(pt::str_split("a,b,,c", ",", 1)) == "['a', 'b,,c']");
  CHECK(pt::to_str(pt::str_split("a,b,,c", ",", 2)) == "['a', 'b', ',c']");
  CHECK(pt::to_str(pt::str_split("a,b", ",", 0)) == "['a,b']" && pt::to_str(pt::str_split("a,b", ",", -7)) == "['a', 'b']");
  CHECK(pt::to_str(pt::str_split("", ",", 3)) == "['']" && pt::to_str(pt::str_split(",a", ",", 5)) == "['', 'a']");
  // start と end は Python のスライスと同じく切り詰める（負は後ろから）。値は python3 で確かめた。
  const Str t = "abcabcabc";
  CHECK(pt::str_find(t, "c", 3) == 5 && pt::str_find(t, "c", 6, 8) == -1 && pt::str_find(t, "c", -3) == 8);
  CHECK(pt::str_find(t, "a", -100) == 0 && pt::str_find(t, "a", 0, -3) == 0 && pt::str_find(t, "a", 100) == -1);
  CHECK(pt::str_find(t, "a", 1, 0) == -1 && pt::str_find("abc", "", 5) == -1 && pt::str_find("abc", "", 3) == 3);
  CHECK(pt::str_find("", "") == 0 && pt::str_find("", "", 1) == -1);
  CHECK(pt::str_rfind(t, "a", 0, 7) == 6 && pt::str_rfind(t, "a", -4, -1) == 6 && pt::str_rfind(t, "c", 0, 2) == -1);
  CHECK(pt::str_rfind(t, "", 2, 5) == 5 && pt::str_rfind(t, "", 5, 2) == -1);
  CHECK(pt::str_count(t, "abc", 1) == 2 && pt::str_count(t, "abc", 0, 6) == 2 && pt::str_count(t, "a", -5) == 1);
  CHECK(pt::str_count(t, "", 1) == 9 && pt::str_count(t, "", 100) == 0 && pt::str_count(t, "", 0, -100) == 1);
  CHECK(pt::str_count(t, "", -2) == 3 && pt::str_count("abc", "", 1) == 3 && pt::str_count("abc", "", 4) == 0);
  CHECK(pt::str_index_of(t, "c", 3) == 5 && pt::str_index_of(t, "b", -2, 9) == 7 && pt::str_index_of(t, "", 9) == 9);
  CHECK(pt::str_startswith(t, "bc", 1) && !pt::str_startswith(t, "abc", 3, 5) && pt::str_startswith(t, "c", -1));
  CHECK(pt::str_startswith(t, "", 9) && !pt::str_startswith(t, "", 10) && !pt::str_startswith(t, "a", 0, 0));
  CHECK(pt::str_endswith(t, "ab", 0, 5) && pt::str_endswith(t, "abc", 3, 6) && pt::str_endswith(t, "bc", -3, 100));
  CHECK(pt::str_endswith(t, "", 9) && !pt::str_endswith(t, "", 3, 2) && !pt::str_endswith(t, "c", 0, -1));
  // 2×10^5 バイトでも線形の時間で終わる。
  Str big;
  for (int i = 0; i < 100000; ++i) big += "a,";
  const auto t0 = std::chrono::steady_clock::now();
  CHECK(pt::str_split(big, ",").len() == 100001);
  CHECK(pt::str_replace(big, ",", ";;").size() == 300000);
  CHECK(pt::str_replace(big, "", "-").size() == 400001);
  CHECK(pt::str_count(big, "a") == 100000);
  pt::List<Str> parts = pt::str_split(big, ",");
  CHECK(pt::str_join(",", pt::iter(parts)) == big);
  CHECK(pt::str_split(Str(200000, ' ') + "x").len() == 1);
  const auto ms = std::chrono::duration_cast<std::chrono::milliseconds>(std::chrono::steady_clock::now() - t0).count();
  CHECK(ms < 2000);
}

// f 文字列の書式（format.hpp）。期待値は python3 の format(x, spec)。
static void format_specs() {
  // Spec{fill, align, sign, alt, zero, width, grouping, precision, type}。ないものは 0 か -1。
  const auto sp = [](char fill, char align, char sign, bool alt, bool zero, i64 width, char grouping, i64 precision,
                     char type) { return pt::Spec{fill, align, sign, alt, zero, width, grouping, precision, type}; };
  // int
  CHECK(pt::format(i64(42), sp(' ', 0, 0, false, false, 5, 0, -1, 0)) == "   42");
  CHECK(pt::format(i64(42), sp('*', '^', 0, false, false, 7, 0, -1, 0)) == "**42***");
  CHECK(pt::format(i64(42), sp(' ', '=', '+', false, false, 6, 0, -1, 0)) == "+   42");
  CHECK(pt::format(i64(-42), sp('0', 0, 0, false, true, 5, 0, -1, 0)) == "-0042");  // "05"
  CHECK(pt::format(i64(42), sp('0', '<', 0, false, true, 5, 0, -1, 0)) == "42000");  // "<05"
  CHECK(pt::format(i64(-1234567), sp(' ', 0, 0, false, false, -1, ',', -1, 0)) == "-1,234,567");
  // 0 で詰めるときは、詰めた 0 にも区切りを入れる。区切りで始まらないように、幅を1つ越えることもある。
  CHECK(pt::format(i64(-1234567), sp('0', 0, 0, false, true, 15, ',', -1, 0)) == "-00,001,234,567");
  CHECK(pt::format(i64(1234), sp('0', 0, 0, false, true, 8, ',', -1, 0)) == "0,001,234");
  CHECK(pt::format(i64(0xABCDEF), sp('0', 0, 0, true, true, 12, '_', -1, 'x')) == "0x0_00ab_cdef");
  CHECK(pt::format(i64(-255), sp('0', 0, 0, true, true, 10, 0, -1, 'x')) == "-0x00000ff");
  CHECK(pt::format(i64(42), sp(' ', 0, 0, true, false, -1, 0, -1, 'X')) == "0X2A");
  CHECK(pt::format(std::numeric_limits<i64>::min(), sp(' ', 0, 0, true, false, -1, 0, -1, 'b')) ==
        "-0b1000000000000000000000000000000000000000000000000000000000000000");
  CHECK(pt::format(std::numeric_limits<i64>::min(), sp(' ', 0, 0, false, false, -1, ',', -1, 0)) ==
        "-9,223,372,036,854,775,808");
  // int を float にして書く。2**53 + 1 は偶数に丸める。
  CHECK(pt::format(i64(9007199254740993), sp(' ', 0, 0, false, false, -1, 0, -1, 'f')) == "9007199254740992.000000");
  CHECK(pt::format(i64(42), sp(' ', 0, 0, false, false, -1, 0, 1, '%')) == "4200.0%");
  // float：正確な2進の値を偶数丸めする。
  CHECK(pt::format(0.125, sp(' ', 0, 0, false, false, -1, 0, 2, 'f')) == "0.12");
  CHECK(pt::format(2.675, sp(' ', 0, 0, false, false, -1, 0, 2, 'f')) == "2.67");
  CHECK(pt::format(2.5, sp(' ', 0, 0, false, false, -1, 0, 0, 'f')) == "2");
  CHECK(pt::format(1.5, sp(' ', 0, 0, false, false, -1, 0, 100, 'f')) == "1." + Str(100, '0').replace(0, 1, "5"));
  CHECK(pt::format(1e300, sp(' ', 0, 0, false, false, -1, 0, 2, 'f')).size() == 304);
  CHECK(pt::format(1e308, sp(' ', 0, 0, false, false, -1, ',', 0, 'f')).size() == 411);
  CHECK(pt::format(5e-324, sp(' ', 0, 0, false, false, -1, 0, 1100, 'e')).size() == 1107);
  CHECK(pt::format(0.1, sp(' ', 0, 0, false, false, -1, 0, 1000, 'g')) ==
        "0.1000000000000000055511151231257827021181583404541015625");
  CHECK(pt::format(1e-300, sp(' ', 0, 0, false, false, -1, 0, 2, 'E')) == "1.00E-300");
  CHECK(pt::format(123456789.0, sp(' ', 0, 0, false, false, -1, 0, -1, 'g')) == "1.23457e+08");
  CHECK(pt::format(1.0, sp(' ', 0, 0, true, false, -1, 0, -1, 'g')) == "1.00000");
  CHECK(pt::format(3.14159, sp(' ', 0, 0, true, false, -1, 0, 0, 'e')) == "3.e+00");
  CHECK(pt::format(0.5, sp(' ', 0, 0, true, false, -1, 0, 0, '%')) == "50.%");
  CHECK(pt::format(1234.5, sp('0', 0, 0, false, true, 12, ',', 2, 'f')) == "0,001,234.50");
  CHECK(pt::format(1234567.891, sp(' ', 0, 0, false, false, -1, '_', 3, 'f')) == "1_234_567.891");
  CHECK(pt::format(-0.0, sp(' ', 0, 0, false, false, -1, 0, 1, 'f')) == "-0.0");
  CHECK(pt::format(-0.0, sp(' ', 0, 0, false, false, -1, 0, -1, 'g')) == "-0");
  // 型を書かない float は repr と同じ桁。
  CHECK(pt::format(1e16, sp(' ', 0, 0, true, false, -1, 0, -1, 0)) == "1.e+16");
  CHECK(pt::format(-2.5, sp(' ', '=', 0, false, false, 8, 0, -1, 0)) == "-    2.5");
  CHECK(pt::format(12345.0, sp(' ', 0, 0, false, false, -1, ',', -1, 0)) == "12,345.0");
  // nan と inf。nan の符号は出さない。0 で詰めると inf の前に 0 が入る（Python と同じ）。
  const f64 nan = std::numeric_limits<f64>::quiet_NaN(), inf = std::numeric_limits<f64>::infinity();
  CHECK(pt::format(-nan, sp(' ', 0, '+', false, false, -1, 0, -1, 0)) == "+nan");
  CHECK(pt::format(nan, sp(' ', 0, 0, false, false, -1, 0, -1, 'F')) == "NAN");
  CHECK(pt::format(inf, sp('0', 0, 0, false, true, 8, 0, -1, 0)) == "00000inf");
  CHECK(pt::format(-inf, sp(' ', 0, 0, false, false, 10, 0, 2, 'f')) == "      -inf");
  CHECK(pt::format(inf, sp(' ', 0, 0, false, false, -1, 0, -1, '%')) == "inf%");
  // str：幅と精度はバイトで数える（判断12）。
  CHECK(pt::format(Str("abc"), sp('*', '^', 0, false, false, 7, 0, -1, 0)) == "**abc**");
  CHECK(pt::format(Str("abc"), sp(' ', 0, 0, false, false, 6, 0, -1, 0)) == "abc   ");
  CHECK(pt::format(Str("abc"), sp(' ', '^', 0, false, false, 6, 0, -1, 's')) == " abc  ");
  CHECK(pt::format(Str("abc"), sp(' ', '>', 0, false, false, 5, 0, 1, 0)) == "    a");
  CHECK(pt::format(Str("abc"), sp(' ', '<', 0, false, false, 2, 0, -1, 0)) == "abc");
  CHECK(pt::format(Str("\xe3\x81\x82"), sp(' ', '>', 0, false, false, 4, 0, -1, 0)) == " \xe3\x81\x82");
}

int main() {
  list_basic();
  extend_loop();
  list_sort();
  list_compare_and_add();
  list_repr();
  list_bool_reference();
  vtuple();
  iteration();
  unpack();
  read_list();
  dict_basic();
  dict_churn();
  dict_items();
  set_basic();
  set_update();
  copy_after_removal();
  ranges();
  iter_parts();
  iter_consumers();
  generators();
  function_parts();
  vtuple_keys();
  slices();
  str_methods();
  format_specs();
  if (failures != 0) {
    std::fprintf(stderr, "%d 件の CHECK が失敗しました\n", failures);
    return 1;
  }
  return 0;
}

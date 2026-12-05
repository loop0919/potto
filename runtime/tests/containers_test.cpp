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
  c.clear();
  CHECK(c.len() == 0 && !pt::truthy(c));
}

// 1要素の extend を繰り返しても、append と同じ程度の時間で終わる（容量を倍々に増やす）。
static void extend_loop() {
  pt::List<i64> a;
  const pt::List<i64> one{7};
  const auto t0 = std::chrono::steady_clock::now();
  for (i64 i = 0; i < 200000; ++i) a.extend(one);
  const auto ms = std::chrono::duration_cast<std::chrono::milliseconds>(std::chrono::steady_clock::now() - t0).count();
  CHECK(a.len() == 200000 && a.get(-1) == 7);
  CHECK(ms < 1000);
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

static void unpack() {
  auto [p, q] = pt::unpack<2>(pt::List<i64>{7, 8});
  CHECK(p == 7 && q == 8);
}

int main() {
  list_basic();
  extend_loop();
  list_compare_and_add();
  list_repr();
  list_bool_reference();
  vtuple();
  iteration();
  unpack();
  if (failures != 0) {
    std::fprintf(stderr, "%d 件の CHECK が失敗しました\n", failures);
    return 1;
  }
  return 0;
}

// SPDX-License-Identifier: CC0-1.0
// ランタイムの単体テスト。tests/runtime.rs が POTTO_CHECKED=1 と 0 でコンパイルして動かす。
// 期待値はすべて python3 (3.14) で同じ式を計算して確かめたものである。
#include "potto.hpp"

using pt::f64;
using pt::i64;
using pt::Str;

static int failures = 0;

#define CHECK(e)                                                                         \
  do {                                                                                   \
    if (!(e)) {                                                                          \
      std::fprintf(stderr, "runtime_test.cpp:%d: CHECK(%s) が失敗しました\n", __LINE__, #e); \
      ++failures;                                                                        \
    }                                                                                    \
  } while (0)

// NaN 同士と、0.0 と -0.0 の区別まで含めて同じか。
static bool same(f64 a, f64 b) {
  if (std::isnan(a) || std::isnan(b)) return std::isnan(a) && std::isnan(b);
  return a == b && std::signbit(a) == std::signbit(b);
}

static void int_semantics() {
  CHECK(pt::floordiv(7, 2) == 3);   CHECK(pt::floordiv(-7, 2) == -4);
  CHECK(pt::floordiv(7, -2) == -4); CHECK(pt::floordiv(-7, -2) == 3);
  CHECK(pt::mod(-7, 3) == 2);       CHECK(pt::mod(7, -3) == -2);     CHECK(pt::mod(-7, -3) == -1);
  CHECK(pt::ipow(2, 62) == 4611686018427387904LL); CHECK(pt::ipow(-3, 3) == -27); CHECK(pt::ipow(0, 0) == 1);
  CHECK(pt::pow_mod(2, 10, 1000) == 24); CHECK(pt::pow_mod(-2, 3, 5) == 2);
  CHECK(pt::int_from_str(" 42\n") == 42); CHECK(pt::int_from_str("1_000") == 1000);
  CHECK(pt::int_from_str("ff", 16) == 255); CHECK(pt::int_from_float(-3.9) == -3);

  // a // b と a % b。2**63 付近を含む。
  struct { i64 a, b, q, r; } divs[] = {
      {-7, -3, 2, -1}, {-7, -1, 7, 0}, {-7, 1, -7, 0}, {-7, 3, -3, 2},
      {-7, INT64_MAX, -1, 9223372036854775800LL}, {-7, INT64_MIN, 0, -7},
      {-7, 4611686018427387904LL, -1, 4611686018427387897LL},
      {-1, -3, 0, -1}, {-1, -1, 1, 0}, {-1, 1, -1, 0}, {-1, 3, -1, 2},
      {-1, INT64_MAX, -1, 9223372036854775806LL}, {-1, INT64_MIN, 0, -1},
      {-1, 4611686018427387904LL, -1, 4611686018427387903LL},
      {0, -3, 0, 0}, {0, -1, 0, 0}, {0, 1, 0, 0}, {0, 3, 0, 0}, {0, INT64_MAX, 0, 0}, {0, INT64_MIN, 0, 0},
      {1, -3, -1, -2}, {1, -1, -1, 0}, {1, 1, 1, 0}, {1, 3, 0, 1}, {1, INT64_MAX, 0, 1},
      {1, INT64_MIN, -1, -9223372036854775807LL}, {1, 4611686018427387904LL, 0, 1},
      {7, -3, -3, -2}, {7, -1, -7, 0}, {7, 1, 7, 0}, {7, 3, 2, 1}, {7, INT64_MAX, 0, 7},
      {7, INT64_MIN, -1, -9223372036854775801LL},
      {INT64_MIN, -3, 3074457345618258602LL, -2}, {INT64_MIN, 1, INT64_MIN, 0},
      {INT64_MIN, 3, -3074457345618258603LL, 1}, {INT64_MIN, INT64_MAX, -2, 9223372036854775806LL},
      {INT64_MIN, INT64_MIN, 1, 0}, {INT64_MIN, 4611686018427387904LL, -2, 0},
      {-9223372036854775807LL, -3, 3074457345618258602LL, -1}, {-9223372036854775807LL, -1, INT64_MAX, 0},
      {-9223372036854775807LL, 3, -3074457345618258603LL, 2}, {-9223372036854775807LL, INT64_MAX, -1, 0},
      {-9223372036854775807LL, INT64_MIN, 0, -9223372036854775807LL},
      {INT64_MAX, -3, -3074457345618258603LL, -2}, {INT64_MAX, -1, -9223372036854775807LL, 0},
      {INT64_MAX, 1, INT64_MAX, 0}, {INT64_MAX, 3, 3074457345618258602LL, 1}, {INT64_MAX, INT64_MAX, 1, 0},
      {INT64_MAX, INT64_MIN, -1, -1}, {INT64_MAX, 4611686018427387904LL, 1, 4611686018427387903LL},
  };
  for (auto& d : divs) {
    CHECK(pt::floordiv(d.a, d.b) == d.q);
    CHECK(pt::mod(d.a, d.b) == d.r);
  }
  // Python では -2**63 % -1 == 0。どちらのモードでも止まらず 0 になる。
  CHECK(pt::mod(INT64_MIN, -1) == 0);

  struct { i64 base, exp, want; } pows[] = {
      {2, 62, 4611686018427387904LL}, {-3, 3, -27}, {0, 0, 1}, {-2, 63, INT64_MIN},
      {3, 39, 4052555153018976267LL}, {-1, 4611686018427387905LL, -1}, {-1, 4611686018427387904LL, 1},
      {1, INT64_MAX, 1}, {0, 5, 0}, {5, 0, 1}, {-5, 1, -5}, {10, 18, 1000000000000000000LL},
      {-10, 18, 1000000000000000000LL}, {7, 22, 3909821048582988049LL},
  };
  for (auto& p : pows) CHECK(pt::ipow(p.base, p.exp) == p.want);

  // pow(a, b, m)。Python 3.8 以降と同じく、負の指数は逆元を使い、結果の符号は m に合わせる。
  struct { i64 a, b, m, want; } pow_mods[] = {
      {2, 10, 1000, 24}, {-2, 3, 5, 2}, {2, -1, 5, 3}, {3, -2, 7, 4}, {2, 10, -7, -5}, {0, 0, 1, 0},
      {5, 0, -7, -6}, {0, -1, 1, 0}, {2, -1, -1, 0}, {3, -1, -7, -2}, {-3, -1, 7, 2},
      {3, 1000000000000000000LL, INT64_MAX, 849845927178902840LL},
      {2, 62, INT64_MIN, -4611686018427387904LL}, {-1, 1, INT64_MIN, -1},
      {INT64_MAX, INT64_MAX, 9223372036854775806LL, 1}, {INT64_MIN, 3, INT64_MAX, 9223372036854775806LL},
      {123456789, -1, 998244353, 25170271}, {5, INT64_MIN, 7, 2}, {5, INT64_MAX, -1000000007, -858230853},
      {0, 0, 5, 1},
  };
  for (auto& p : pow_mods) CHECK(pt::pow_mod(p.a, p.b, p.m) == p.want);

  struct { i64 a, n, want; } lshifts[] = {
      {1, 62, 4611686018427387904LL}, {-1, 63, INT64_MIN}, {0, 1000, 0}, {3, 1, 6}, {-3, 4, -48}, {1, 0, 1},
  };
  for (auto& s : lshifts) CHECK(pt::lshift(s.a, s.n) == s.want);
  struct { i64 a, n, want; } rshifts[] = {
      {-1, 64, -1}, {5, 64, 0}, {-1, 63, -1}, {-8, 1, -4}, {-7, 1, -4}, {INT64_MIN, 63, -1},
      {INT64_MAX, 62, 1}, {INT64_MIN, 1000, -1}, {7, 1000, 0}, {12345, 0, 12345},
  };
  for (auto& s : rshifts) CHECK(pt::rshift(s.a, s.n) == s.want);

  CHECK(pt::add(2, 3) == 5);  CHECK(pt::add(INT64_MAX, -1) == INT64_MAX - 1);
  CHECK(pt::sub(2, 3) == -1); CHECK(pt::sub(INT64_MIN, -1) == INT64_MIN + 1);
  CHECK(pt::mul(-4, 5) == -20); CHECK(pt::mul(-1, INT64_MAX) == -INT64_MAX);
  CHECK(pt::mul(-4611686018427387904LL, 2) == INT64_MIN);
  CHECK(pt::neg(5) == -5);    CHECK(pt::neg(INT64_MAX) == -INT64_MAX);
  CHECK(pt::iabs(-5) == 5);   CHECK(pt::iabs(INT64_MIN + 1) == INT64_MAX); CHECK(pt::iabs(0) == 0);
  pt::check_range_step(1);
  pt::check_range_step(-1);

  // 検査を外したときは、桁あふれは 2**64 を法として巻き戻る（未定義動作にしない）。
  if constexpr (!pt::checked) {
    CHECK(pt::add(INT64_MAX, 1) == INT64_MIN);
    CHECK(pt::sub(INT64_MIN, 1) == INT64_MAX);
    CHECK(pt::mul(1LL << 62, 4) == 0);
    CHECK(pt::neg(INT64_MIN) == INT64_MIN);
    CHECK(pt::iabs(INT64_MIN) == INT64_MIN);
    CHECK(pt::floordiv(INT64_MIN, -1) == INT64_MIN);
    CHECK(pt::ipow(2, 63) == INT64_MIN);
    CHECK(pt::ipow(2, 64) == 0);
    CHECK(pt::ipow(3, 41) == -420491770248316829LL);  // 3**41 を 2**64 で割った余りを符号つきにした値
    CHECK(pt::lshift(1, 64) == 0);
    CHECK(pt::lshift(3, 62) == -4611686018427387904LL);
    CHECK(pt::int_from_str("9223372036854775808") == INT64_MIN);
    CHECK(pt::int_from_str("18446744073709551617") == 1);
    CHECK(pt::int_from_str("99999999999999999999999") == 200376420520689663LL);
    CHECK(pt::int_from_float(1e19) == -8446744073709551616LL);
    CHECK(pt::int_from_float(-1e19) == 8446744073709551616LL);
    CHECK(pt::int_from_float(1.8446744073709552e19) == 0);
  }
}

static void int_parse() {
  struct { const char* s; i64 base, want; } ok[] = {
      {" 42\n", 10, 42}, {"1_000", 10, 1000}, {"ff", 16, 255}, {"+5", 10, 5}, {" -5 ", 10, -5},
      {"007", 10, 7}, {"\v12\f", 10, 12}, {"-0", 10, 0}, {"0xff", 16, 255}, {"0x_ff", 16, 255},
      {"0b101", 2, 5}, {"0o17", 8, 15}, {"0o17", 0, 15}, {"0x1f", 0, 31}, {"00", 0, 0}, {"0_0", 0, 0},
      {"10", 0, 10}, {"z", 36, 35}, {"Z", 36, 35}, {"12", 3, 5}, {"0b1", 16, 177}, {"0B1", 0, 1},
      {"-0x10", 16, -16}, {"  0x10  ", 16, 16}, {"0XAbC", 16, 2748},
      {"-9223372036854775808", 10, INT64_MIN}, {"9223372036854775807", 10, INT64_MAX},
      {"-0b1", 0, -1}, {"+0o7", 0, 7}, {"0_7", 8, 7}, {"1_2_3", 10, 123}, {"\t\r\n 9 \t", 10, 9},
      {"0", 0, 0}, {"-0", 0, 0}, {"0x7fffffffffffffff", 0, INT64_MAX},
      {"-0x8000000000000000", 0, INT64_MIN}, {"0o_7", 8, 7}, {"1010", 2, 10},
  };
  for (auto& c : ok) {
    i64 v = 0;
    CHECK(pt::detail::parse_int(c.s, c.base, v) == pt::detail::ParseInt::ok);
    CHECK(v == c.want);
    CHECK(pt::int_from_str(c.s, c.base) == c.want);
  }
  struct { const char* s; i64 base; } bad[] = {
      {"1__0", 10}, {"_1", 10}, {"1_", 10}, {"- 5", 10}, {"", 10}, {"  ", 10}, {"0x10", 10},
      {"1 0", 10}, {"\x1c" "42\x1f", 10}, {"+_1", 10}, {"ff_", 16}, {"010", 0}, {"13", 3}, {"0x", 16},
      {"0x__ff", 16}, {"0_x1", 0}, {"0b_", 0}, {"0b2", 2}, {"08", 8}, {"g", 16}, {"+", 10}, {"-", 10},
      {"0x-1", 16}, {"1.0", 10}, {"1e3", 10}, {"--1", 10}, {"0_1", 0}, {"0__0", 0},
  };
  for (auto& c : bad) {
    i64 v = 0;
    CHECK(pt::detail::parse_int(c.s, c.base, v) == pt::detail::ParseInt::bad);
  }
  // 64 ビットに収まらない値。v には 2**64 を法とした値が入る。
  struct { const char* s; i64 base, wrapped; } over[] = {
      {"9223372036854775808", 10, INT64_MIN}, {"-9223372036854775809", 10, INT64_MAX},
      {"18446744073709551616", 10, 0}, {"18446744073709551617", 10, 1},
      {"99999999999999999999999", 10, 200376420520689663LL}, {"0x10000000000000000", 16, 0},
      {"-18446744073709551615", 10, 1},
  };
  for (auto& c : over) {
    i64 v = 0;
    CHECK(pt::detail::parse_int(c.s, c.base, v) == pt::detail::ParseInt::overflow);
    CHECK(v == c.wrapped);
  }

  CHECK(pt::int_from_float(3.9) == 3);
  CHECK(pt::int_from_float(-0.0) == 0);
  CHECK(pt::int_from_float(9223372036854774784.0) == 9223372036854774784LL);  // 2**63 未満で最大の double
  CHECK(pt::int_from_float(-9223372036854775808.0) == INT64_MIN);
  CHECK(pt::int_from_float(1e18) == 1000000000000000000LL);
}

static void float_repr() {
  CHECK(pt::repr_float(3.0) == "3.0");     CHECK(pt::repr_float(0.1) == "0.1");
  CHECK(pt::repr_float(1e16) == "1e+16");  CHECK(pt::repr_float(1e15) == "1000000000000000.0");
  CHECK(pt::repr_float(1e-5) == "1e-05");  CHECK(pt::repr_float(0.0001) == "0.0001");
  CHECK(pt::repr_float(-0.0) == "-0.0");   CHECK(pt::repr_float(1.0 / 3) == "0.3333333333333333");
  CHECK(pt::repr_float(1.5e300) == "1.5e+300"); CHECK(pt::repr_float(12345678901234567.0) == "1.2345678901234568e+16");
  CHECK(pt::repr_float(INFINITY) == "inf");
  CHECK(pt::ffloordiv(-7.5, 2) == -4.0);   CHECK(pt::fmod_py(-7.5, 2) == 0.5); CHECK(pt::fmod_py(7.5, -2) == -0.5);

  struct { f64 x; const char* want; } reprs[] = {
      {-INFINITY, "-inf"}, {NAN, "nan"}, {-NAN, "nan"}, {0.0, "0.0"}, {5e-324, "5e-324"},
      {1.7976931348623157e+308, "1.7976931348623157e+308"}, {9.223372036854776e+18, "9.223372036854776e+18"},
      {-9.223372036854776e+18, "-9.223372036854776e+18"}, {123456789.123, "123456789.123"},
      {1e+22, "1e+22"}, {1e-07, "1e-07"}, {9999999999999998.0, "9999999999999998.0"},
      {0.00012345, "0.00012345"}, {1.23e-18, "1.23e-18"}, {100.0, "100.0"}, {-1.5, "-1.5"},
      {2.5e-05, "2.5e-05"}, {1e+100, "1e+100"}, {0.30000000000000004, "0.30000000000000004"},
      {4.35, "4.35"}, {1.5e-323, "1.5e-323"}, {1.0000000000000002, "1.0000000000000002"},
      {1234560000000000.0, "1234560000000000.0"},
  };
  for (auto& r : reprs) CHECK(pt::repr_float(r.x) == r.want);
}

static void float_ops() {
  // a // b と a % b（Python の float_floor_div と float_rem をなぞる）。
  struct { f64 a, b, q, r; } divs[] = {
      {5.0, INFINITY, 0.0, 5.0}, {-5.0, INFINITY, -1.0, INFINITY}, {INFINITY, 5.0, NAN, NAN},
      {5.0, -INFINITY, -1.0, -INFINITY}, {-5.0, -INFINITY, 0.0, -5.0}, {0.0, -3.0, -0.0, -0.0},
      {-0.0, 3.0, -0.0, 0.0}, {7.0, 0.5, 14.0, 0.0}, {-7.0, 0.5, -14.0, 0.0},
      {1e+308, 1e-308, INFINITY, 3.498445546245627e-309}, {-7.5, 2.0, -4.0, 0.5}, {7.5, -2.0, -4.0, -0.5},
      {-7.5, -2.0, 3.0, -1.5}, {0.0, 2.0, 0.0, 0.0}, {-0.0, 2.0, -0.0, 0.0}, {0.0, -2.0, -0.0, -0.0},
      {6.0, -3.0, -2.0, -0.0}, {-6.0, 3.0, -2.0, 0.0}, {1.0, 0.1, 9.0, 0.09999999999999995},
      {NAN, 1.0, NAN, NAN}, {1.0, NAN, NAN, NAN}, {-1e-300, 1e+300, -1.0, 1e+300},
      {1e+300, -1e-300, -INFINITY, -5.108445149146398e-301}, {3.0, 3.0, 1.0, 0.0},
      {-1e+16, 3.0, -3333333333333335.0, 2.0},
  };
  for (auto& d : divs) {
    CHECK(same(pt::ffloordiv(d.a, d.b), d.q));
    CHECK(same(pt::fmod_py(d.a, d.b), d.r));
  }

  // int / int は Python と同じく、正確な商を1回だけ丸める。
  struct { i64 a, b; f64 want; } idivs[] = {
      {5326005833764337302LL, -125LL, -4.2608046670114696e+16},
      {8618508352017306108LL, -2878940491LL, -2993638937.2965703},
      {-8677810281153918397LL, 5LL, -1.7355620562307837e+18},
      {5618315319235403330LL, 797079190098LL, 7048628.779964306},
      {-5065955204473268760LL, -19657763LL, 257707614262.7861},
      {9007199254740993LL, 1LL, 9007199254740992.0}, {INT64_MIN, -1LL, 9.223372036854776e+18},
      {0LL, -5LL, -0.0}, {0LL, 5LL, 0.0}, {INT64_MAX, INT64_MAX, 1.0}, {1LL, 3LL, 0.3333333333333333},
      {INT64_MIN, 3LL, -3.0744573456182584e+18}, {7LL, 2LL, 3.5}, {-7LL, 2LL, -3.5},
      {INT64_MAX, 1LL, 9.223372036854776e+18}, {1LL, INT64_MAX, 1.0842021724855044e-19},
      {1LL, INT64_MIN, -1.0842021724855044e-19}, {9007199254740993LL, 9007199254740995LL, 0.9999999999999998},
  };
  for (auto& d : idivs) CHECK(same(pt::truediv(d.a, d.b), d.want));
  CHECK(same(pt::truediv(1.0, 4.0), 0.25));
  CHECK(same(pt::truediv(i64{1}, 4.0), 0.25));
  CHECK(same(pt::truediv(1.0, i64{-4}), -0.25));
  CHECK(same(pt::truediv(1e308, 1e-308), INFINITY));

  struct { f64 a, b, want; } fpows[] = {
      {-8.0, 3.0, -512.0}, {-8.0, 2.0, 64.0}, {10.0, -400.0, 0.0}, {2.0, 0.5, 1.4142135623730951},
      {NAN, 0.0, 1.0}, {1.0, NAN, 1.0}, {-1.0, INFINITY, 1.0}, {0.5, -INFINITY, INFINITY},
      {INFINITY, -1.0, 0.0}, {-INFINITY, 3.0, -INFINITY}, {-INFINITY, -3.0, -0.0}, {-INFINITY, 2.0, INFINITY},
      {0.0, 0.0, 1.0}, {-0.0, 3.0, -0.0}, {-0.0, 2.0, 0.0}, {-1.0, 1e+300, 1.0}, {-INFINITY, 0.5, INFINITY},
      {0.0, -INFINITY, INFINITY}, {-0.0, -INFINITY, INFINITY}, {-1.0, NAN, NAN}, {NAN, NAN, NAN},
      {-2.0, -INFINITY, 0.0}, {2.0, 10.0, 1024.0}, {-2.0, -1.0, -0.5}, {1.5, 2.0, 2.25}, {-0.0, 0.5, 0.0},
      {0.0, 3.0, 0.0}, {2.0, INFINITY, INFINITY}, {0.5, INFINITY, 0.0}, {-1.0, -INFINITY, 1.0},
      {1.0, -INFINITY, 1.0}, {-1.0, 3.0, -1.0}, {-1.0, 1.152921504606847e+18, 1.0}, {2.0, -1074.0, 5e-324},
      {2.0, -1080.0, 0.0}, {-2.0, -1075.0, -0.0}, {10.0, 308.0, 1e+308}, {NAN, 1.0, NAN},
      {-8.0, -3.0, -0.001953125},
  };
  for (auto& p : fpows) CHECK(same(pt::fpow(p.a, p.b), p.want));

  struct { const char* s; f64 want; } floats[] = {
      {"1_000.5", 1000.5}, {"1e1_0", 10000000000.0}, {".5", 0.5}, {"5.", 5.0}, {" 1.5\n", 1.5},
      {"+1.5", 1.5}, {"-1.5", -1.5}, {"1e-5", 1e-05}, {"1E5", 100000.0}, {"inf", INFINITY},
      {"-Infinity", -INFINITY}, {"INFINITY", INFINITY}, {"nan", NAN}, {"-NaN", NAN}, {"+nan", NAN},
      {"1e400", INFINITY}, {"-1e400", -INFINITY}, {"1e-400", 0.0}, {"-1e-400", -0.0},
      {"1.5e3_0", 1.5e+30}, {"1_2.3_4e1_0", 123400000000.0}, {"-0.0", -0.0}, {"4.9e-324", 5e-324},
      {"2.4703282292062328e-324", 5e-324}, {"2.4703282292062327e-324", 0.0}, {"0.1e-0", 0.1},
      {"1e0001", 10.0}, {"\t\v\f\r 42 ", 42.0}, {"0", 0.0}, {"00.000", 0.0}, {"1e-1_0", 1e-10},
      {"+.5e+5", 50000.0}, {"123456789012345678901234567890", 1.2345678901234568e+29},
      {"0.1000000000000000055511151231257827021181583404541015625", 0.1}, {"iNf", INFINITY},
      {"+inFinity", INFINITY},
  };
  for (auto& f : floats) {
    f64 v = 0;
    CHECK(pt::detail::parse_float(f.s, v));
    CHECK(same(v, f.want));
    CHECK(same(pt::float_from_str(f.s), f.want));
  }
  const char* bad_floats[] = {
      "1_e5", "1._5", "1.5_", "._5", ".", " ", "", "1e", "e5", "1e+", "infinit", "infinityy", "0x1p3",
      "nan(1)", "\x1c" "1.5", "1.5\x1f", "1d5", "1.5f", "1__0.0", "_1.0", "1.0_", "- 1.5", "++1", "1e5.0",
      "inf inf", "1 .5", "1e_5", "1e5_", "−1",
  };
  for (const char* s : bad_floats) {
    f64 v = 0;
    CHECK(!pt::detail::parse_float(s, v));
  }

  // int と float の比較は Python と同じく正確に行う。順に ==, !=, <, <=, >, >=。
  struct { i64 a; f64 b; bool want_if[6], want_fi[6]; } cmps[] = {
      {9007199254740993LL, 9007199254740992.0, {false, true, false, false, true, true}, {false, true, true, true, false, false}},
      {9007199254740992LL, 9007199254740992.0, {true, false, false, true, false, true}, {true, false, false, true, false, true}},
      {INT64_MAX, 9.223372036854776e+18, {false, true, true, true, false, false}, {false, true, false, false, true, true}},
      {INT64_MIN, -9.223372036854776e+18, {true, false, false, true, false, true}, {true, false, false, true, false, true}},
      {INT64_MIN, -9.223372036854778e+18, {false, true, false, false, true, true}, {false, true, true, true, false, false}},
      {INT64_MAX, 9.223372036854775e+18, {false, true, false, false, true, true}, {false, true, true, true, false, false}},
      {0, -0.0, {true, false, false, true, false, true}, {true, false, false, true, false, true}},
      {0, 0.5, {false, true, true, true, false, false}, {false, true, false, false, true, true}},
      {0, -0.5, {false, true, false, false, true, true}, {false, true, true, true, false, false}},
      {-1, -0.5, {false, true, true, true, false, false}, {false, true, false, false, true, true}},
      {1, NAN, {false, true, false, false, false, false}, {false, true, false, false, false, false}},
      {5, INFINITY, {false, true, true, true, false, false}, {false, true, false, false, true, true}},
      {5, -INFINITY, {false, true, false, false, true, true}, {false, true, true, true, false, false}},
      {INT64_MIN, -INFINITY, {false, true, false, false, true, true}, {false, true, true, true, false, false}},
      {INT64_MAX, INFINITY, {false, true, true, true, false, false}, {false, true, false, false, true, true}},
      {3, 3.0, {true, false, false, true, false, true}, {true, false, false, true, false, true}},
      {-3, -2.9999999999999996, {false, true, true, true, false, false}, {false, true, false, false, true, true}},
      {-9223372036854775807LL, -9.223372036854776e+18, {false, true, false, false, true, true}, {false, true, true, true, false, false}},
  };
  for (auto& c : cmps) {
    bool got_if[6] = {pt::eq_if(c.a, c.b), pt::ne_if(c.a, c.b), pt::lt_if(c.a, c.b),
                      pt::le_if(c.a, c.b), pt::gt_if(c.a, c.b), pt::ge_if(c.a, c.b)};
    bool got_fi[6] = {pt::eq_fi(c.b, c.a), pt::ne_fi(c.b, c.a), pt::lt_fi(c.b, c.a),
                      pt::le_fi(c.b, c.a), pt::gt_fi(c.b, c.a), pt::ge_fi(c.b, c.a)};
    for (int k = 0; k < 6; ++k) {
      CHECK(got_if[k] == c.want_if[k]);
      CHECK(got_fi[k] == c.want_fi[k]);
    }
  }
  CHECK(pt::cmp_if(1, NAN) == 2);
  CHECK(pt::cmp_if(1, 2.0) == -1);
  CHECK(pt::cmp_if(2, 2.0) == 0);
  CHECK(pt::cmp_if(3, 2.0) == 1);
}

static void str_ops() {
  CHECK(pt::repr_str("it's") == "\"it's\"");  CHECK(pt::repr_str("a\"b'c") == "'a\"b\\'c'");
  CHECK(pt::repr_str("\n") == "'\\n'");      CHECK(pt::repr_str("あ") == "'あ'");
  CHECK(pt::str_index("abc", -1) == "c");    CHECK(pt::str_repeat("ab", -1) == "");
  CHECK(pt::ord("あ") == 12354);             CHECK(pt::chr(12354) == "あ");
  CHECK(pt::to_str(std::tuple<pt::i64, pt::Str, double>{1, "a", 2.0}) == "(1, 'a', 2.0)");
  CHECK(pt::to_str(std::tuple<pt::i64>{1}) == "(1,)");
  CHECK(pt::to_str(true) == "True");         CHECK(pt::to_str(pt::None{}) == "None");

  struct { Str s; const char* want; } reprs[] = {
      {"a\\b", "'a\\\\b'"}, {Str("\t\r\0\x1f\x7f", 5), "'\\t\\r\\x00\\x1f\\x7f'"},
      {"\x0b\x0c", "'\\x0b\\x0c'"}, {"\"", "'\"'"}, {"'", "\"'\""}, {"\"'", "'\"\\''"}, {"", "''"},
  };
  for (auto& r : reprs) CHECK(pt::repr_str(r.s) == r.want);

  CHECK(pt::str_index("abc", 0) == "a");
  CHECK(pt::str_index("abc", 2) == "c");
  CHECK(pt::str_index("abc", -3) == "a");
  CHECK(pt::str_repeat("ab", 3) == "ababab");
  CHECK(pt::str_repeat("ab", 0) == "");
  CHECK(pt::str_repeat("", 5) == "");

  // UTF-8 の1文字。境目の値と、Python で書ける代用対（サロゲート）も往復する。
  struct { i64 cp; Str bytes; } chars[] = {
      {0, Str("\0", 1)}, {0x41, "A"}, {0x7F, "\x7f"}, {0x80, "\xc2\x80"}, {0x7FF, "\xdf\xbf"},
      {0x800, "\xe0\xa0\x80"}, {0xD800, "\xed\xa0\x80"}, {0xFFFF, "\xef\xbf\xbf"},
      {0x10000, "\xf0\x90\x80\x80"}, {0x1F600, "😀"}, {0x10FFFF, "\xf4\x8f\xbf\xbf"},
  };
  for (auto& c : chars) {
    CHECK(pt::chr(c.cp) == c.bytes);
    CHECK(pt::ord(c.bytes) == c.cp);
  }
  CHECK(pt::ord("é") == 233);
}

static void print_ops() {
  CHECK(pt::to_str(i64{-42}) == "-42");
  CHECK(pt::to_str(INT64_MIN) == "-9223372036854775808");
  CHECK(pt::to_str(false) == "False");
  CHECK(pt::to_str(Str("x")) == "x");
  CHECK(pt::to_str(-0.0) == "-0.0");
  CHECK(pt::to_str(std::tuple<>{}) == "()");
  CHECK(pt::to_str(std::tuple<std::tuple<>>{}) == "((),)");
  CHECK(pt::to_str(std::tuple<std::tuple<i64, std::tuple<f64, Str>>, bool, pt::None, f64, std::tuple<Str>>{
            {1, {2.5, "x"}}, true, {}, -0.0, {"a\""}}) == "((1, (2.5, 'x')), True, None, -0.0, ('a\"',))");
  CHECK(pt::to_str(std::tuple<i64, Str, Str>{1, "a\nb", "\\"}) == "(1, 'a\\nb', '\\\\')");
  CHECK(pt::repr(Str("a")) == "'a'");
  CHECK(pt::repr(i64{1}) == "1");
  CHECK(pt::repr(2.0) == "2.0");

  CHECK(pt::truthy(i64{3}));  CHECK(!pt::truthy(i64{0}));
  CHECK(pt::truthy(NAN));     CHECK(!pt::truthy(-0.0));   CHECK(pt::truthy(0.5));
  CHECK(pt::truthy(true));    CHECK(!pt::truthy(false));
  CHECK(!pt::truthy(Str(""))); CHECK(pt::truthy(Str(" ")));
  CHECK(!pt::truthy(pt::None{}));
  CHECK(!pt::truthy(std::tuple<>{})); CHECK(pt::truthy(std::tuple<i64>{0}));
}

static void misc() {
  POTTO_LINE(12);
  CHECK(pt::cur_line == 12);
  // assert_ の文言は失敗したときだけ作る（Python の assert c, msg と同じ）。
  int made = 0;
  pt::assert_(true, [&] { ++made; return Str("m"); });
  CHECK(made == 0);
  pt::assert_(true);
  pt::assert_(true, Str("m"));
  if constexpr (!pt::checked) {
    pt::assert_(false);
    pt::assert_(false, Str("m"));
  }
}

int main() {
  int_semantics();
  int_parse();
  float_repr();
  float_ops();
  str_ops();
  print_ops();
  misc();
  if (failures != 0) {
    std::fprintf(stderr, "%d 件の CHECK が失敗しました\n", failures);
    return 1;
  }
  return 0;
}

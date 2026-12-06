// SPDX-License-Identifier: CC0-1.0
// 実行時エラーと入出力を確かめる小さなプログラム。tests/runtime.rs が第1引数でどれを動かすか選ぶ。
#include <fcntl.h>

#include "potto.hpp"

using pt::f64;
using pt::i64;
using pt::Str;

static std::string_view which;

// 定数のまま渡すと、g++ が計算を先に済ませてしまうことがあるので、volatile を通す。
static i64 v(i64 x) {
  volatile i64 y = x;
  return y;
}
static f64 vf(f64 x) {
  volatile f64 y = x;
  return y;
}

template <class T>
static void show(const T& x) {
  pt::print(" ", "\n", x);
}

struct UnsetP {
  i64 x;
};

static int body() {
  pt::file_name = "c.pto";
  POTTO_LINE(3);
  const std::string_view w = which;

  // 0 での割り算。どちらのモードでも止まる。
  if (w == "floordiv_zero") show(pt::floordiv(v(7), v(0)));
  // 行がわからない（build は行を記録しない）ときは、ファイル名だけを出す。
  else if (w == "zero_div_no_line") {
    POTTO_LINE(0);
    show(pt::floordiv(v(7), v(0)));
  }
  else if (w == "mod_zero") show(pt::mod(v(7), v(0)));
  else if (w == "truediv_int_zero") show(pt::truediv(v(1), v(0)));
  else if (w == "truediv_zero") show(pt::truediv(vf(1.0), vf(0.0)));
  else if (w == "truediv_neg_zero") show(pt::truediv(vf(1.0), vf(-0.0)));
  else if (w == "ffloordiv_zero") show(pt::ffloordiv(vf(1.0), vf(0.0)));
  else if (w == "fmod_zero") show(pt::fmod_py(vf(1.0), vf(0.0)));
  else if (w == "fpow_zero_negative") show(pt::fpow(vf(0.0), vf(-1.0)));
  else if (w == "pow_mod_zero") show(pt::pow_mod(v(2), v(3), v(0)));
  // Python で例外になる値。どちらのモードでも止まる。
  else if (w == "pow_mod_no_inverse") show(pt::pow_mod(v(2), v(-1), v(4)));
  else if (w == "ipow_negative") show(pt::ipow(v(2), v(-1)));
  else if (w == "range_step_zero") pt::check_range_step(v(0));
  else if (w == "lshift_negative") show(pt::lshift(v(1), v(-1)));
  else if (w == "rshift_negative") show(pt::rshift(v(1), v(-1)));
  else if (w == "int_from_str_bad") show(pt::int_from_str(Str("x")));
  else if (w == "int_from_str_spaces") show(pt::int_from_str(Str(" 1 2 ")));
  else if (w == "int_base_bad") show(pt::int_from_str(Str("1"), v(37)));
  else if (w == "float_from_str_bad") show(pt::float_from_str(Str("1e")));
  else if (w == "int_from_nan") show(pt::int_from_float(vf(NAN)));
  else if (w == "int_from_inf") show(pt::int_from_float(vf(INFINITY)));
  else if (w == "int_from_neg_inf") show(pt::int_from_float(vf(-INFINITY)));
  else if (w == "fpow_complex") show(pt::fpow(vf(-8.0), vf(1.0 / 3)));
  else if (w == "fpow_overflow") show(pt::fpow(vf(10.0), vf(400.0)));
  else if (w == "ord_two") show(pt::ord(Str("ab")));
  else if (w == "ord_empty") show(pt::ord(Str("")));
  else if (w == "ord_broken") show(pt::ord(Str("\xe3")));
  else if (w == "chr_big") show(pt::chr(v(0x110000)));
  else if (w == "chr_negative") show(pt::chr(v(-1)));
  // 桁あふれ。run（POTTO_CHECKED=1）だけ止まり、build では 2**64 を法として巻き戻る。
  else if (w == "add_overflow") show(pt::add(v(INT64_MAX), v(1)));
  else if (w == "sub_overflow") show(pt::sub(v(INT64_MIN), v(1)));
  else if (w == "mul_overflow") show(pt::mul(v(1LL << 62), v(4)));
  else if (w == "neg_overflow") show(pt::neg(v(INT64_MIN)));
  else if (w == "abs_overflow") show(pt::iabs(v(INT64_MIN)));
  else if (w == "floordiv_overflow") show(pt::floordiv(v(INT64_MIN), v(-1)));
  else if (w == "mod_min_minus_one") show(pt::mod(v(INT64_MIN), v(-1)));
  else if (w == "ipow_overflow") show(pt::ipow(v(2), v(63)));
  else if (w == "lshift_overflow") show(pt::lshift(v(3), v(62)));
  else if (w == "lshift_overflow_big") show(pt::lshift(v(1), v(64)));
  // 文字列や float から int に変えた値のあふれは、build でも止まる。
  else if (w == "int_from_str_overflow") show(pt::int_from_str(Str("9223372036854775808")));
  else if (w == "int_from_float_overflow") show(pt::int_from_float(vf(1e19)));
  // 範囲外の添字と assert。run だけ検査する。
  else if (w == "index_out_of_range") show(pt::str_index(Str("abc"), v(3)));
  else if (w == "index_negative_out_of_range") show(pt::str_index(Str("abc"), v(-4)));
  else if (w == "assert_plain") { pt::assert_(v(0) == 1); show(Str("ok")); }
  else if (w == "assert_msg") { pt::assert_(v(0) == 1, Str("x は 0 です")); show(Str("ok")); }
  else if (w == "assert_lazy") { pt::assert_(v(0) == 1, [] { return Str("後で作る"); }); show(Str("ok")); }
  // 出力は、失敗・exit・終わりの前に送り出す。
  else if (w == "flush_on_fail") { show(Str("partial")); show(pt::floordiv(v(1), v(0))); }
  else if (w == "exit_code") { show(Str("bye")); pt::exit(v(3)); }
  else if (w == "exit_wrap") pt::exit(v(259));
  // C++ の例外は「メモリが足りません」で止まる。
  else if (w == "repeat_huge") show(pt::str_repeat(Str("ab"), v(INT64_C(1) << 62)));
  else if (w == "throw_bad_alloc") throw std::bad_alloc();
  // ノンブロッキングの標準出力でも、出力を捨てずに書き切る。
  else if (w == "nonblocking_output") {
    ::fcntl(1, F_SETFL, ::fcntl(1, F_GETFL) | O_NONBLOCK);
    for (i64 i = 0; i < 200000; ++i) show(i);
    show(Str("end"));
  }
  else if (w == "print") {
    pt::print(" ", "\n", i64{1}, 2.5, true, pt::None{}, Str("s"), std::tuple<i64, Str>{1, "a"});
    pt::print(", ", "!\n", i64{0}, -0.0, 1e16, 1e-5);
    pt::print(" ", "\n");
    pt::print("-", "", Str("a"), Str("b"));
    pt::print(" ", "\n", Str("c"));
    pt::print(" | ", "\n", std::tuple<>{}, std::tuple<std::tuple<>>{},
              std::tuple<i64, std::tuple<f64, Str>>{1, {2.5, "x"}}, std::tuple<bool, pt::None, f64>{true, {}, -0.0},
              std::tuple<Str>{"it's"});
    pt::print(" ", "\n", INT64_MIN, INT64_MAX, false);
  } else if (w == "print_many") {
    // 出力のバッファより大きい出力。
    for (i64 i = 0; i < 100000; ++i) show(i);
    show(Str(200000, 'x'));
    show(Str("end"));
  }
  // 入力。
  else if (w == "input") {
    i64 a = pt::read_int();
    i64 b = pt::read_int();
    Str s = pt::input_line();
    Str t = pt::input_line();
    show(a);
    show(b);
    show(s);
    show(t);
  } else if (w == "input_repr") {
    // 入力を行ごとに読み、repr で出す。行がなくなったら「入力が足りません」で止まる。
    for (;;) show(pt::repr(pt::input_line()));
  } else if (w == "input_token_then_lines") {
    show(pt::read_int());
    for (;;) show(pt::repr(pt::input_line()));
  } else if (w == "input_tokens") {
    show(pt::read_float());
    show(pt::read_float());
    show(pt::read_float());
    show(pt::read_int());
    show(pt::read_token());
    show(pt::read_int());
  } else if (w == "input_big") {
    i64 n = pt::read_int();
    i64 sum = 0;
    for (i64 i = 0; i < n; ++i) sum = pt::add(sum, pt::read_int());
    show(sum);
    show(i64(pt::input_line().size()));
    show(pt::input_line());
  } else if (w == "input_mixed") {
    // トークンと行を混ぜて読む。
    show(pt::read_int());
    show(pt::repr(pt::input_line()));
    show(pt::read_int());
    show(pt::read_int());
    show(pt::repr(pt::input_line()));
    show(pt::repr(pt::input_line()));
    show(pt::repr(pt::input_line()));
  } else if (w == "unset_object") {
    pt::Obj<UnsetP> p;
    show(p->x);
  } else if (w == "nonblocking_input") {
    // ノンブロッキングの標準入力でも、入力の終わりと取り違えずに待つ。
    ::fcntl(0, F_SETFL, ::fcntl(0, F_GETFL) | O_NONBLOCK);
    show(pt::mul(pt::read_int(), 2));
  } else if (w == "interactive") {
    show(Str("?"));
    i64 x = pt::read_int();
    show(pt::mul(x, 2));
  } else {
    std::fprintf(stderr, "知らないケースです: %.*s\n", int(w.size()), w.data());
    return 99;
  }
  return 0;
}

int main(int argc, char** argv) {
  if (argc > 1) which = argv[1];
  return pt::run_main(body);
}

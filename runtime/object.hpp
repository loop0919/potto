// SPDX-License-Identifier: CC0-1.0
// potto.hpp から読み込む部品で、単独では完結しない（ほかの部品を potto.hpp の順に前提とする）。
// クラスのオブジェクトのハンドル（pt::Obj）と、特殊メソッドへのつなぎ。
// list.hpp・dict.hpp・print.hpp の pt::repr・pt::hash・pt::truthy の呼び出しが、定義の時点でここの関数を見つけるため、list.hpp より前に置く。
#pragma once
#include "str.hpp"

namespace pt {

// 値の構造体（フィールドだけを持つ）の基底。pt を ADL の名前空間にするためだけにある。
struct ValueObj {};

namespace detail {
template <class T>
struct ObjBox {
  i64 rc = 1;
  T v;
};
}  // namespace detail

// 参照カウントで共有するオブジェクト。コピーは同じオブジェクトを指す。参照カウントは非アトミックで、循環した参照は回収しない。
template <class T>
class Obj {
 public:
  using pt_class = T;
  Obj() noexcept : box_(nullptr) {}
  Obj(const Obj& o) noexcept : box_(o.box_) {
    if (box_ != nullptr) ++box_->rc;
  }
  Obj(Obj&& o) noexcept : box_(o.box_) { o.box_ = nullptr; }
  // 代入元が、手放すオブジェクトの中にあっても読めるように、先に新しい指し先を確保してから手放す（cur = cur->next）。
  Obj& operator=(const Obj& o) noexcept {
    auto* nb = o.box_;
    if (nb != nullptr) ++nb->rc;
    release();
    box_ = nb;
    return *this;
  }
  Obj& operator=(Obj&& o) noexcept {
    auto* nb = o.box_;
    o.box_ = nullptr;
    release();
    box_ = nb;
    return *this;
  }
  ~Obj() { release(); }

  template <class... A>
  static Obj make(A&&... a) {
    Obj o;
    o.box_ = new detail::ObjBox<T>{1, T{std::forward<A>(a)...}};
    return o;
  }

  // 何も指さないときの検査は、POTTO_CHECKED のときだけ。
  T* operator->() const {
    if (checked && box_ == nullptr) [[unlikely]]
      fail(msg::unset_object);
    return &box_->v;
  }
  // 同じオブジェクトか（is）。
  bool same(const Obj& o) const noexcept { return box_ == o.box_; }
  u64 id() const noexcept { return static_cast<u64>(reinterpret_cast<std::uintptr_t>(box_)); }

 private:
  void release() noexcept {
    if (box_ != nullptr && --box_->rc == 0) delete box_;
  }
  detail::ObjBox<T>* box_;
};

namespace detail {
template <class T>
struct IsObj : std::false_type {};
template <class T>
struct IsObj<Obj<T>> : std::true_type {};
}  // namespace detail

template <class T>
concept UserClass = detail::IsObj<T>::value || std::is_base_of_v<ValueObj, T>;

// Python の object.__repr__ と同じ形の文字列 `<__main__.名前 object at 0x…>`（16進は id）。__repr__ のないクラスの
// pt_repr（生成したコードが書く）が使う。表示はできないので、実行時エラーの文言（`a.index(x)` の x など）にだけ出る。
inline Str object_repr(std::string_view name, u64 id) {
  char hex[16];
  const auto r = std::to_chars(hex, hex + sizeof hex, id, 16);
  Str s = "<__main__.";
  s += name;
  s += " object at 0x";
  s.append(hex, r.ptr);
  s += '>';
  return s;
}

namespace detail {
// repr の途中のオブジェクトの id（ReprGuard）。
inline std::vector<u64> repr_busy;
}  // namespace detail

// dataclass の repr（生成したコードの pt_repr）の間、そのオブジェクトを repr の途中として覚える。Python の
// reprlib.recursive_repr と同じく、途中のオブジェクトの repr は "..." にする（自分を含むオブジェクトも表示できる）。
class ReprGuard {
 public:
  explicit ReprGuard(u64 id) : busy_(std::ranges::find(detail::repr_busy, id) != detail::repr_busy.end()) {
    if (!busy_) detail::repr_busy.push_back(id);
  }
  ~ReprGuard() {
    if (!busy_) detail::repr_busy.pop_back();
  }
  ReprGuard(const ReprGuard&) = delete;
  ReprGuard& operator=(const ReprGuard&) = delete;
  // 同じオブジェクトの repr の途中か。
  bool busy() const noexcept { return busy_; }

 private:
  bool busy_;
};

// 生成したコードが、クラスごとにグローバル名前空間に pt_str・pt_repr・pt_eq・pt_hash・pt_lt を書く。
// 下の関数は、それを ADL で呼ぶ（インスタンス化のときに見つかればよい）。
template <UserClass T>
Str to_str(const T& x) {
  return pt_str(x);
}
template <UserClass T>
Str repr(const T& x) {
  return pt_repr(x);
}
template <UserClass T>
u64 hash(const T& x) {
  return pt_hash(x);
}
template <UserClass T>
bool truthy(const T&) {
  return true;
}

// Obj の == は、Python のリストや辞書と同じく、同じオブジェクトなら先に等しいとする。
template <UserClass T>
bool operator==(const T& a, const T& b) {
  if constexpr (detail::IsObj<T>::value) {
    return a.same(b) || pt_eq(a, b);
  } else {
    return pt_eq(a, b);
  }
}
template <UserClass T>
bool operator<(const T& a, const T& b) {
  return pt_lt(a, b);
}
template <UserClass T>
bool operator>(const T& a, const T& b) {
  return pt_lt(b, a);
}
// std::tuple と List の比べ（== でない最初の要素の < で決める）を、Python と同じにするために要る。
template <UserClass T>
std::partial_ordering operator<=>(const T& a, const T& b) {
  if (a == b) return std::partial_ordering::equivalent;
  if (pt_lt(a, b)) return std::partial_ordering::less;
  if (pt_lt(b, a)) return std::partial_ordering::greater;
  return std::partial_ordering::unordered;
}

}  // namespace pt

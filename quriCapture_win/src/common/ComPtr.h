#pragma once
//
// COM 스마트 포인터 별칭.
// WRL::ComPtr은 헤더 온리에 오버헤드가 없어 그대로 사용한다.
//
#include <wrl/client.h>

namespace qc {

template <class T>
using ComPtr = Microsoft::WRL::ComPtr<T>;

}  // namespace qc

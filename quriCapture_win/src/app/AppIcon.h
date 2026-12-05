#pragma once

#include <windows.h>

namespace qc {

// 실행 파일에 박힌 앱 아이콘을 쓰임새에 맞는 크기로 꺼낸다.
//
// .ico 안에는 16/32/48/64/128/256px 그림이 따로 들어 있다. LoadImage에
// LR_DEFAULTSIZE를 주면 늘 SM_CXICON(보통 32px) 한 장만 나오고, 그걸 트레이에
// 넘기면 Windows가 16px로 줄여 그린다 — 16px 전용으로 그려 둔 그림을 두고
// 32px를 뭉갠 것을 보게 된다. 그래서 크기를 명시해 꺼낸다.
//
// 두 함수 모두 LR_SHARED로 불러 캐시를 공유하므로 DestroyIcon을 부르면 안 된다.
// (LR_SHARED는 시스템 표준 크기에만 안전한데, SM_CXICON/SM_CXSMICON이 바로 그것이다.)
HICON AppIconLarge(HINSTANCE instance);   // 창 제목 표시줄, Alt+Tab, 작업 표시줄
HICON AppIconSmall(HINSTANCE instance);   // 트레이, 창 왼쪽 위 작은 아이콘

}  // namespace qc

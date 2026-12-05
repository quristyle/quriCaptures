#pragma once

#include <d2d1.h>

#include <string>

namespace qc {

// ---------------------------------------------------------------------------
// 색을 다루는 작은 도구들 — 16진 표기, HSV 변환.
//
// 색 선택기와 설정 파일이 같이 쓴다. 설정에는 "#FF3B30"처럼 사람이 읽고
// 손으로 고칠 수 있는 글자로 적는다 — 숫자 셋을 적어 두면 파일을 열어 봐도
// 무슨 색인지 알 수 없다.
//
// 선택기(editor/ColorPicker)에 두지 않고 공용으로 뺀 이유: 설정 파서가
// 색 글자를 확인해야 하는데, 그것 때문에 설정이 편집 창의 UI 헤더를
// 끌어오게 할 수는 없다.
// ---------------------------------------------------------------------------

// "#RRGGBB" · "#RGB" · "#RRGGBBAA". '#'은 있어도 없어도 된다.
//
// 설정 파일은 사람이 손으로 고치는 파일이라 **무엇이든 들어올 수 있다.**
// 길이만 보고 자르면 안 되고, 16진 숫자인지 먼저 확인한다.
bool ParseHexColor(const std::wstring& text, D2D1_COLOR_F& out);

// 불투명하면 "#RRGGBB", 반투명이면 "#RRGGBBAA".
//
// 반투명일 때만 여덟 자리로 적는다 — 설정 파일을 열었을 때 익숙한 여섯
// 자리가 그대로 보이고, 알파가 붙은 줄만 눈에 띈다.
std::wstring FormatHexColor(const D2D1_COLOR_F& color);

// RGB ↔ HSV. 색상 0~360, 채도·명도 0~1.
void RgbToHsv(const D2D1_COLOR_F& color, float& hue, float& sat, float& val);
D2D1_COLOR_F HsvToRgb(float hue, float sat, float val, float alpha);

// 8비트로 내렸을 때 같은 색인지. 떠다니는 소수점 때문에 == 로는 못 본다.
// 알파까지 본다 — 같은 빨강이라도 투명도가 다르면 다른 색이다.
bool SameColor(const D2D1_COLOR_F& a, const D2D1_COLOR_F& b);

}  // namespace qc

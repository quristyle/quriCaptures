#include "common/Color.h"

#include <algorithm>
#include <cmath>
#include <cstdio>
#include <cwctype>

namespace qc {

namespace {

float Clamp01(float v) { return (std::max)(0.0f, (std::min)(1.0f, v)); }

uint8_t ToByte(float v) {
  return static_cast<uint8_t>((std::max)(0.0f, (std::min)(255.0f, v * 255.0f + 0.5f)));
}

}  // namespace

void RgbToHsv(const D2D1_COLOR_F& color, float& hue, float& sat, float& val) {
  const float r = color.r;
  const float g = color.g;
  const float b = color.b;
  const float max = (std::max)(r, (std::max)(g, b));
  const float min = (std::min)(r, (std::min)(g, b));
  const float d = max - min;

  if (d <= 1e-6f) {
    hue = 0.0f;
  } else if (max == r) {
    hue = 60.0f * std::fmod((g - b) / d, 6.0f);
  } else if (max == g) {
    hue = 60.0f * ((b - r) / d + 2.0f);
  } else {
    hue = 60.0f * ((r - g) / d + 4.0f);
  }
  if (hue < 0.0f) {
    hue += 360.0f;
  }
  sat = max <= 1e-6f ? 0.0f : d / max;
  val = max;
}

D2D1_COLOR_F HsvToRgb(float hue, float sat, float val, float alpha) {
  hue = std::fmod(std::fmod(hue, 360.0f) + 360.0f, 360.0f);
  sat = Clamp01(sat);
  val = Clamp01(val);

  const float c = val * sat;
  const float x = c * (1.0f - std::fabs(std::fmod(hue / 60.0f, 2.0f) - 1.0f));
  const float m = val - c;

  float r = 0.0f;
  float g = 0.0f;
  float b = 0.0f;
  switch (static_cast<int>(hue / 60.0f)) {
    case 0: r = c; g = x; break;
    case 1: r = x; g = c; break;
    case 2: g = c; b = x; break;
    case 3: g = x; b = c; break;
    case 4: r = x; b = c; break;
    default: r = c; b = x; break;
  }
  return D2D1::ColorF(r + m, g + m, b + m, Clamp01(alpha));
}

bool ParseHexColor(const std::wstring& text, D2D1_COLOR_F& out) {
  std::wstring s = text;
  // 앞뒤 공백과 '#' 제거
  while (!s.empty() && (s.front() == L' ' || s.front() == L'\t')) s.erase(s.begin());
  while (!s.empty() && (s.back() == L' ' || s.back() == L'\t' || s.back() == L'\r')) s.pop_back();
  if (!s.empty() && s.front() == L'#') {
    s.erase(s.begin());
  }
  // 16진 숫자인지 먼저 본다. 길이만 보고 자르면 엉뚱한 글자를 숫자로 읽는다.
  for (const wchar_t c : s) {
    if (!iswxdigit(c)) {
      return false;
    }
  }

  auto byte_at = [&s](size_t i) {
    return static_cast<float>(wcstoul(s.substr(i, 2).c_str(), nullptr, 16)) / 255.0f;
  };
  if (s.size() == 8) {
    out = D2D1::ColorF(byte_at(0), byte_at(2), byte_at(4), byte_at(6));
    return true;
  }
  if (s.size() == 6) {
    out = D2D1::ColorF(byte_at(0), byte_at(2), byte_at(4), 1.0f);
    return true;
  }
  if (s.size() == 3) {
    auto nib = [&s](size_t i) {
      const unsigned long v = wcstoul(s.substr(i, 1).c_str(), nullptr, 16);
      return static_cast<float>(v * 17) / 255.0f;  // 0xA → 0xAA
    };
    out = D2D1::ColorF(nib(0), nib(1), nib(2), 1.0f);
    return true;
  }
  return false;
}

std::wstring FormatHexColor(const D2D1_COLOR_F& color) {
  wchar_t buffer[16]{};
  const uint8_t a = ToByte(color.a);
  // 불투명하면 여섯 자리로 적는다 — 설정 파일을 열었을 때 익숙한 모양이
  // 그대로 보이고, 알파가 붙은 줄만 눈에 띈다.
  if (a == 255) {
    swprintf_s(buffer, L"#%02X%02X%02X", ToByte(color.r), ToByte(color.g), ToByte(color.b));
  } else {
    swprintf_s(buffer, L"#%02X%02X%02X%02X", ToByte(color.r), ToByte(color.g), ToByte(color.b), a);
  }
  return buffer;
}

bool SameColor(const D2D1_COLOR_F& a, const D2D1_COLOR_F& b) {
  return ToByte(a.r) == ToByte(b.r) && ToByte(a.g) == ToByte(b.g) &&
         ToByte(a.b) == ToByte(b.b) && ToByte(a.a) == ToByte(b.a);
}

}  // namespace qc

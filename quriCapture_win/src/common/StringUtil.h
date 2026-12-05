#pragma once

#include <windows.h>

#include <string>

namespace qc {

std::wstring Utf8ToWide(std::string_view utf8);
std::string WideToUtf8(std::wstring_view wide);

// HRESULT를 "0x80070005 (액세스가 거부되었습니다)" 형태로 풀어 준다.
std::wstring HresultToString(HRESULT hr);

// yyyyMMdd_HHmmss (파일명용)
std::wstring TimestampForFilename();

}  // namespace qc

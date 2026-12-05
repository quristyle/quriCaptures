#include "io/FileNamer.h"

#include <windows.h>

#include <atomic>
#include <format>

#include "common/StringUtil.h"

namespace qc {
namespace {

std::atomic<uint32_t> g_sequence{1};

void ReplaceAll(std::wstring& text, const std::wstring& from, const std::wstring& to) {
  size_t position = 0;
  while ((position = text.find(from, position)) != std::wstring::npos) {
    text.replace(position, from.size(), to);
    position += to.size();
  }
}

// 파일명에 쓸 수 없는 문자를 걸러낸다.
std::wstring SanitizeName(std::wstring name) {
  const std::wstring invalid = L"\\/:*?\"<>|";
  for (wchar_t& c : name) {
    if (invalid.find(c) != std::wstring::npos || c < 32) {
      c = L'_';
    }
  }
  while (!name.empty() && (name.back() == L' ' || name.back() == L'.')) {
    name.pop_back();
  }
  return name.empty() ? L"quriCapture" : name;
}

}  // namespace

bool EnsureDirectory(const std::wstring& path) {
  if (path.empty()) {
    return false;
  }
  const DWORD attributes = GetFileAttributesW(path.c_str());
  if (attributes != INVALID_FILE_ATTRIBUTES) {
    return (attributes & FILE_ATTRIBUTE_DIRECTORY) != 0;
  }

  const size_t slash = path.find_last_of(L'\\');
  if (slash != std::wstring::npos && slash > 2) {
    EnsureDirectory(path.substr(0, slash));
  }
  return CreateDirectoryW(path.c_str(), nullptr) != 0 ||
         GetLastError() == ERROR_ALREADY_EXISTS;
}

const wchar_t* ExtensionFor(ImageFormat format) {
  switch (format) {
    case ImageFormat::Jpeg: return L"jpg";
    case ImageFormat::Bmp: return L"bmp";
    case ImageFormat::Png: break;
  }
  return L"png";
}

std::wstring BuildCapturePath(const std::wstring& directory, const std::wstring& name_template,
                              ImageFormat format) {
  SYSTEMTIME now{};
  GetLocalTime(&now);

  const std::wstring date = std::format(L"{:04}{:02}{:02}", now.wYear, now.wMonth, now.wDay);
  const std::wstring time = std::format(L"{:02}{:02}{:02}", now.wHour, now.wMinute, now.wSecond);

  std::wstring name = name_template.empty() ? L"quriCapture_{date}_{time}" : name_template;
  ReplaceAll(name, L"{date}", date);
  ReplaceAll(name, L"{time}", time);
  ReplaceAll(name, L"{datetime}", date + L"_" + time);
  ReplaceAll(name, L"{seq}", std::to_wstring(g_sequence.fetch_add(1)));
  name = SanitizeName(std::move(name));

  const std::wstring extension = ExtensionFor(format);
  std::wstring candidate = directory + L"\\" + name + L"." + extension;

  // 같은 초에 여러 장을 찍으면 이름이 겹친다.
  for (int suffix = 2; suffix < 1000; ++suffix) {
    if (GetFileAttributesW(candidate.c_str()) == INVALID_FILE_ATTRIBUTES) {
      break;
    }
    candidate = std::format(L"{}\\{}_{}.{}", directory, name, suffix, extension);
  }
  return candidate;
}

}  // namespace qc

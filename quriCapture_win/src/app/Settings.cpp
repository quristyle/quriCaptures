#include "app/Settings.h"

#include <windows.h>

#include <knownfolders.h>
#include <shlobj.h>

#include <algorithm>
#include <cstdio>
#include <map>
#include <string>
#include <vector>

#include "app/HotkeyManager.h"
#include "common/Color.h"
#include "common/Logger.h"
#include "common/StringUtil.h"
#include "io/FileNamer.h"

namespace qc {

// Settings.h는 windows.h를 쓰지 않으려고 보조키 값을 손으로 적어 두었다.
// 어느 쪽이 바뀌어도 조용히 어긋나지 않게 여기서 맞춰 본다.
static_assert(kModAlt == MOD_ALT, "MOD_ALT 값이 바뀌었습니다");
static_assert(kModControl == MOD_CONTROL, "MOD_CONTROL 값이 바뀌었습니다");
static_assert(kModShift == MOD_SHIFT, "MOD_SHIFT 값이 바뀌었습니다");
static_assert(kModWin == MOD_WIN, "MOD_WIN 값이 바뀌었습니다");
static_assert(kVkPrintScreen == VK_SNAPSHOT, "VK_SNAPSHOT 값이 바뀌었습니다");

namespace {

std::wstring ExecutableDirectory() {
  wchar_t path[MAX_PATH]{};
  const DWORD length = GetModuleFileNameW(nullptr, path, MAX_PATH);
  if (length == 0 || length == MAX_PATH) {
    return {};
  }
  std::wstring full(path, length);
  const size_t slash = full.find_last_of(L'\\');
  return slash == std::wstring::npos ? std::wstring{} : full.substr(0, slash);
}

std::wstring AppDataDirectory() {
  PWSTR raw = nullptr;
  std::wstring result;
  if (SUCCEEDED(SHGetKnownFolderPath(FOLDERID_RoamingAppData, 0, nullptr, &raw)) && raw) {
    result = raw;
    result += L"\\quriCapture";
  }
  if (raw != nullptr) {
    CoTaskMemFree(raw);
  }
  return result;
}

// ---------------------------------------------------------------------------
// 플랫 JSON (한 겹 객체, 값은 문자열/숫자/불리언)
// ---------------------------------------------------------------------------

void SkipSpace(const std::wstring& text, size_t& i) {
  while (i < text.size() && (text[i] == L' ' || text[i] == L'\t' || text[i] == L'\r' ||
                             text[i] == L'\n')) {
    ++i;
  }
}

bool ParseString(const std::wstring& text, size_t& i, std::wstring& out) {
  if (i >= text.size() || text[i] != L'"') {
    return false;
  }
  ++i;
  out.clear();
  while (i < text.size()) {
    const wchar_t c = text[i++];
    if (c == L'"') {
      return true;
    }
    if (c != L'\\') {
      out.push_back(c);
      continue;
    }
    if (i >= text.size()) {
      return false;
    }
    const wchar_t escaped = text[i++];
    switch (escaped) {
      case L'n': out.push_back(L'\n'); break;
      case L't': out.push_back(L'\t'); break;
      case L'r': out.push_back(L'\r'); break;
      case L'u': {
        if (i + 4 > text.size()) {
          return false;
        }
        const std::wstring hex = text.substr(i, 4);
        out.push_back(static_cast<wchar_t>(wcstoul(hex.c_str(), nullptr, 16)));
        i += 4;
        break;
      }
      default: out.push_back(escaped); break;
    }
  }
  return false;
}

// key → 원시 값 문자열 (문자열은 따옴표가 벗겨진 상태)
bool ParseFlatObject(const std::wstring& text, std::map<std::wstring, std::wstring>& out) {
  size_t i = 0;
  SkipSpace(text, i);
  if (i >= text.size() || text[i] != L'{') {
    return false;
  }
  ++i;

  while (true) {
    SkipSpace(text, i);
    if (i < text.size() && text[i] == L'}') {
      return true;
    }

    std::wstring key;
    if (!ParseString(text, i, key)) {
      return false;
    }
    SkipSpace(text, i);
    if (i >= text.size() || text[i] != L':') {
      return false;
    }
    ++i;
    SkipSpace(text, i);

    std::wstring value;
    if (i < text.size() && text[i] == L'"') {
      if (!ParseString(text, i, value)) {
        return false;
      }
    } else if (i < text.size() && text[i] == L'[') {
      // 배열은 통째로 원시 문자열로 담는다. 값 안에 쉼표가 있어 아래의
      // "쉼표까지 읽기"로는 끊을 수 없다. 쪼개는 일은 ParseStringArray가 한다.
      //
      // 파서를 한 겹짜리로 유지한다는 약속(이 파일 위쪽 주석)은 지킨다 —
      // 중첩 객체는 여전히 못 읽고, 문자열 배열 한 가지만 더 받는다.
      const size_t start = i;
      int depth = 0;
      bool in_string = false;
      while (i < text.size()) {
        const wchar_t c = text[i];
        if (in_string) {
          if (c == L'\\') {
            ++i;  // 다음 글자는 건너뛴다
          } else if (c == L'"') {
            in_string = false;
          }
        } else if (c == L'"') {
          in_string = true;
        } else if (c == L'[') {
          ++depth;
        } else if (c == L']') {
          if (--depth == 0) {
            ++i;
            break;
          }
        }
        ++i;
      }
      value = text.substr(start, i - start);
    } else {
      const size_t start = i;
      while (i < text.size() && text[i] != L',' && text[i] != L'}' && text[i] != L'\n') {
        ++i;
      }
      value = text.substr(start, i - start);
      while (!value.empty() && (value.back() == L' ' || value.back() == L'\r')) {
        value.pop_back();
      }
    }
    out[key] = value;

    SkipSpace(text, i);
    if (i < text.size() && text[i] == L',') {
      ++i;
      continue;
    }
    if (i < text.size() && text[i] == L'}') {
      return true;
    }
    return i >= text.size();
  }
}

std::wstring EscapeJson(const std::wstring& text) {
  std::wstring out;
  out.reserve(text.size() + 8);
  for (const wchar_t c : text) {
    switch (c) {
      case L'"': out.append(L"\\\""); break;
      case L'\\': out.append(L"\\\\"); break;
      case L'\n': out.append(L"\\n"); break;
      case L'\r': out.append(L"\\r"); break;
      case L'\t': out.append(L"\\t"); break;
      default: out.push_back(c); break;
    }
  }
  return out;
}

bool ReadFileText(const std::wstring& path, std::wstring& out) {
  HANDLE file = CreateFileW(path.c_str(), GENERIC_READ, FILE_SHARE_READ, nullptr, OPEN_EXISTING,
                            FILE_ATTRIBUTE_NORMAL, nullptr);
  if (file == INVALID_HANDLE_VALUE) {
    return false;
  }
  LARGE_INTEGER size{};
  if (!GetFileSizeEx(file, &size) || size.QuadPart <= 0 || size.QuadPart > 1 << 20) {
    CloseHandle(file);
    return false;
  }
  std::string bytes(static_cast<size_t>(size.QuadPart), '\0');
  DWORD read = 0;
  const bool ok = ReadFile(file, bytes.data(), static_cast<DWORD>(bytes.size()), &read, nullptr) != 0;
  CloseHandle(file);
  if (!ok) {
    return false;
  }
  bytes.resize(read);
  // UTF-8 BOM 제거
  if (bytes.size() >= 3 && static_cast<unsigned char>(bytes[0]) == 0xEF &&
      static_cast<unsigned char>(bytes[1]) == 0xBB &&
      static_cast<unsigned char>(bytes[2]) == 0xBF) {
    bytes.erase(0, 3);
  }
  out = Utf8ToWide(bytes);
  return true;
}

bool WriteFileText(const std::wstring& path, const std::wstring& text) {
  HANDLE file = CreateFileW(path.c_str(), GENERIC_WRITE, 0, nullptr, CREATE_ALWAYS,
                            FILE_ATTRIBUTE_NORMAL, nullptr);
  if (file == INVALID_HANDLE_VALUE) {
    return false;
  }
  const std::string utf8 = WideToUtf8(text);
  DWORD written = 0;
  const bool ok =
      WriteFile(file, utf8.data(), static_cast<DWORD>(utf8.size()), &written, nullptr) != 0;
  CloseHandle(file);
  return ok;
}

bool ToBool(const std::wstring& text, bool fallback) {
  if (text == L"true" || text == L"1") return true;
  if (text == L"false" || text == L"0") return false;
  return fallback;
}

const wchar_t* FormatName(ImageFormat format) {
  switch (format) {
    case ImageFormat::Jpeg: return L"jpg";
    case ImageFormat::Bmp: return L"bmp";
    case ImageFormat::Png: break;
  }
  return L"png";
}

// `["#FF3B30", "#FF9500"]` → 문자열 목록. 파서가 통째로 담아 둔 것을 푼다.
std::vector<std::wstring> ParseStringArray(const std::wstring& raw) {
  std::vector<std::wstring> out;
  size_t i = 0;
  SkipSpace(raw, i);
  if (i >= raw.size() || raw[i] != L'[') {
    return out;
  }
  ++i;
  while (i < raw.size()) {
    SkipSpace(raw, i);
    if (i < raw.size() && raw[i] == L']') {
      break;
    }
    std::wstring item;
    if (!ParseString(raw, i, item)) {
      break;
    }
    out.push_back(item);
    SkipSpace(raw, i);
    if (i < raw.size() && raw[i] == L',') {
      ++i;
      continue;
    }
    break;
  }
  return out;
}

std::wstring FormatStringArray(const std::vector<std::wstring>& items) {
  std::wstring out = L"[";
  for (size_t i = 0; i < items.size(); ++i) {
    if (i != 0) {
      out += L", ";
    }
    out += L"\"" + EscapeJson(items[i]) + L"\"";
  }
  out += L"]";
  return out;
}

ImageFormat FormatFromName(const std::wstring& name, ImageFormat fallback) {
  if (name == L"png") return ImageFormat::Png;
  if (name == L"jpg" || name == L"jpeg") return ImageFormat::Jpeg;
  if (name == L"bmp") return ImageFormat::Bmp;
  return fallback;
}

}  // namespace

std::wstring Settings::ConfigPath() {
  // 포터블 모드: exe 옆에 config.json이 있으면 그것을 쓴다.
  const std::wstring portable = ExecutableDirectory() + L"\\config.json";
  if (GetFileAttributesW(portable.c_str()) != INVALID_FILE_ATTRIBUTES) {
    return portable;
  }
  const std::wstring appdata = AppDataDirectory();
  if (appdata.empty()) {
    return portable;
  }
  return appdata + L"\\config.json";
}

std::wstring Settings::DefaultSaveDirectory() {
  PWSTR raw = nullptr;
  std::wstring result;
  if (SUCCEEDED(SHGetKnownFolderPath(FOLDERID_Pictures, 0, nullptr, &raw)) && raw) {
    result = raw;
    result += L"\\quriCapture";
  }
  if (raw != nullptr) {
    CoTaskMemFree(raw);
  }
  if (result.empty()) {
    result = ExecutableDirectory() + L"\\captures";
  }
  return result;
}

std::vector<std::wstring> DefaultPalette() {
  return {
      L"#FF3B30",  // 빨강
      L"#FF9500",  // 주황
      L"#FFCC00",  // 노랑
      L"#34C759",  // 초록
      L"#00C7BE",  // 청록
      L"#007AFF",  // 파랑
      L"#AF52DE",  // 보라
      L"#1C1C1E",  // 검정
  };
}

void Settings::ApplyDefaults() {
  if (save_directory.empty()) {
    save_directory = DefaultSaveDirectory();
  }
  if (filename_template.empty()) {
    filename_template = L"quriCapture_{date}_{time}";
  }
  if (jpeg_quality < 1 || jpeg_quality > 100) {
    jpeg_quality = 90;
  }
  stroke_smoothing = (std::max)(0, (std::min)(100, stroke_smoothing));
  stroke_alpha = (std::max)(0, (std::min)(255, stroke_alpha));
  if (!(stroke_thickness >= kMinThickness) || !(stroke_thickness <= kMaxThickness)) {
    // NaN도 여기서 걸린다 (비교가 전부 거짓이 된다).
    stroke_thickness = (std::max)(kMinThickness, (std::min)(kMaxThickness, 4.0f));
  }

  // 팔레트는 늘 여덟 칸이어야 한다. 모자라면 기본값으로 채우고, 해석이
  // 안 되는 글자가 있으면 그 자리만 기본값으로 돌린다 — 한 줄 때문에
  // 툴바가 비면 곤란하다.
  const std::vector<std::wstring> defaults = DefaultPalette();
  if (palette.size() > static_cast<size_t>(kPaletteSlots)) {
    palette.resize(static_cast<size_t>(kPaletteSlots));
  }
  while (palette.size() < static_cast<size_t>(kPaletteSlots)) {
    palette.push_back(defaults[palette.size()]);
  }
  for (size_t i = 0; i < palette.size(); ++i) {
    D2D1_COLOR_F parsed{};
    if (!ParseHexColor(palette[i], parsed)) {
      QC_WARN(L"색 \"{}\"을(를) 해석하지 못해 기본값으로 돌립니다", palette[i]);
      palette[i] = defaults[i];
    }
  }

  // 최근 색도 해석되는 것만 남긴다.
  std::vector<std::wstring> kept;
  for (const std::wstring& c : recent_colors) {
    D2D1_COLOR_F parsed{};
    if (ParseHexColor(c, parsed) && kept.size() < static_cast<size_t>(kRecentColors)) {
      kept.push_back(c);
    }
  }
  recent_colors.swap(kept);
}

void Settings::ApplyRecommendedHotkeys() {
  hotkey_region = kDefaultHotkeyRegion;
  hotkey_monitor = kDefaultHotkeyMonitor;
  hotkey_window = kDefaultHotkeyWindow;
  hotkey_repeat = kDefaultHotkeyRepeat;
  // Win+Shift+S는 윈도우가 쥐고 있어 RegisterHotKey가 거절한다. 가로채기를
  // 같이 켜지 않으면 "되돌렸는데 영역 캡처만 안 되는" 상태가 된다.
  grab_reserved_hotkeys = true;
}

bool Settings::Load() {
  const std::wstring path = ConfigPath();
  std::wstring text;
  if (!ReadFileText(path, text)) {
    ApplyDefaults();
    QC_INFO(L"설정 파일이 없어 기본값을 사용합니다: {}", path);
    return true;
  }

  std::map<std::wstring, std::wstring> values;
  if (!ParseFlatObject(text, values)) {
    QC_WARN(L"설정 파일을 해석하지 못해 기본값을 사용합니다: {}", path);
    ApplyDefaults();
    return false;
  }

  auto take = [&values](const wchar_t* key, std::wstring& target) {
    auto found = values.find(key);
    if (found != values.end()) {
      target = found->second;
    }
  };
  auto take_bool = [&values](const wchar_t* key, bool& target) {
    auto found = values.find(key);
    if (found != values.end()) {
      target = ToBool(found->second, target);
    }
  };

  take(L"save_directory", save_directory);
  take(L"filename_template", filename_template);
  take_bool(L"copy_to_clipboard", copy_to_clipboard);
  take_bool(L"save_to_file", save_to_file);
  take_bool(L"include_cursor", include_cursor);
  take_bool(L"show_magnifier", show_magnifier);
  take_bool(L"grab_reserved_hotkeys", grab_reserved_hotkeys);
  take_bool(L"show_capture_border", show_capture_border);
  take_bool(L"notify_on_capture", notify_on_capture);
  take_bool(L"mute_notifications", mute_notifications);
  take_bool(L"open_editor", open_editor);
  take_bool(L"pin_capture", pin_capture);
  {
    auto found = values.find(L"stroke_smoothing");
    if (found != values.end()) {
      try {
        stroke_smoothing = std::stoi(found->second);
      } catch (...) {
        stroke_smoothing = 35;  // 손으로 고친 설정 파일이 깨져 있어도 넘어간다
      }
      stroke_smoothing = (std::max)(0, (std::min)(100, stroke_smoothing));
    }
  }

  {
    auto found = values.find(L"stroke_thickness");
    if (found != values.end()) {
      stroke_thickness = static_cast<float>(_wtof(found->second.c_str()));
    }
  }
  {
    auto found = values.find(L"stroke_alpha");
    if (found != values.end()) {
      stroke_alpha = _wtoi(found->second.c_str());
    }
  }
  {
    auto found = values.find(L"palette");
    if (found != values.end()) {
      palette = ParseStringArray(found->second);
    }
  }
  {
    auto found = values.find(L"recent_colors");
    if (found != values.end()) {
      recent_colors = ParseStringArray(found->second);
    }
  }

  // 손으로 고치다 틀린 단축키 하나 때문에 나머지 설정까지 날리지는 않는다.
  // 해석에 실패하면 그 항목만 기본값으로 두고 경고를 남긴다.
  auto take_hotkey = [&values](const wchar_t* key, Hotkey& target) {
    auto found = values.find(key);
    if (found == values.end()) {
      return;
    }
    UINT modifiers = 0;
    UINT vk = 0;
    if (ParseHotkey(found->second, modifiers, vk)) {
      target.modifiers = modifiers;
      target.key = vk;
    } else {
      QC_WARN(L"단축키를 해석하지 못해 기본값을 씁니다: {} = \"{}\"", key, found->second);
    }
  };
  take_hotkey(L"hotkey_region", hotkey_region);
  take_hotkey(L"hotkey_monitor", hotkey_monitor);
  take_hotkey(L"hotkey_window", hotkey_window);
  take_hotkey(L"hotkey_repeat", hotkey_repeat);

  auto format_entry = values.find(L"format");
  if (format_entry != values.end()) {
    format = FormatFromName(format_entry->second, format);
  }
  auto quality_entry = values.find(L"jpeg_quality");
  if (quality_entry != values.end()) {
    jpeg_quality = static_cast<uint32_t>(_wtoi(quality_entry->second.c_str()));
  }

  ApplyDefaults();
  QC_INFO(L"설정을 불러왔습니다: {}", path);
  return true;
}

bool Settings::Save() const {
  const std::wstring path = ConfigPath();
  const size_t slash = path.find_last_of(L'\\');
  if (slash != std::wstring::npos) {
    EnsureDirectory(path.substr(0, slash));
  }

  std::wstring text;
  text += L"{\n";
  text += L"  \"save_directory\": \"" + EscapeJson(save_directory) + L"\",\n";
  text += L"  \"filename_template\": \"" + EscapeJson(filename_template) + L"\",\n";
  text += std::wstring(L"  \"format\": \"") + FormatName(format) + L"\",\n";
  text += L"  \"jpeg_quality\": " + std::to_wstring(jpeg_quality) + L",\n";
  text += std::wstring(L"  \"copy_to_clipboard\": ") + (copy_to_clipboard ? L"true" : L"false") + L",\n";
  text += std::wstring(L"  \"save_to_file\": ") + (save_to_file ? L"true" : L"false") + L",\n";
  text += std::wstring(L"  \"include_cursor\": ") + (include_cursor ? L"true" : L"false") + L",\n";
  text += std::wstring(L"  \"show_magnifier\": ") + (show_magnifier ? L"true" : L"false") + L",\n";
  text += std::wstring(L"  \"grab_reserved_hotkeys\": ") +
          (grab_reserved_hotkeys ? L"true" : L"false") + L",\n";
  text += std::wstring(L"  \"show_capture_border\": ") + (show_capture_border ? L"true" : L"false") + L",\n";
  text += std::wstring(L"  \"notify_on_capture\": ") + (notify_on_capture ? L"true" : L"false") + L",\n";
  text +=
      std::wstring(L"  \"mute_notifications\": ") + (mute_notifications ? L"true" : L"false") + L",\n";
  text += std::wstring(L"  \"open_editor\": ") + (open_editor ? L"true" : L"false") + L",\n";
  text += std::wstring(L"  \"pin_capture\": ") + (pin_capture ? L"true" : L"false") + L",\n";
  text += L"  \"stroke_smoothing\": " + std::to_wstring(stroke_smoothing) + L",\n";
  {
    // 굵기는 소수점 한 자리까지만 적는다. 1.0000001 같은 값이 파일에
    // 남으면 사람이 고치기 싫어진다.
    wchar_t buffer[32]{};
    swprintf_s(buffer, L"%.1f", stroke_thickness);
    text += std::wstring(L"  \"stroke_thickness\": ") + buffer + L",\n";
  }
  text += L"  \"stroke_alpha\": " + std::to_wstring(stroke_alpha) + L",\n";
  text += L"  \"palette\": " + FormatStringArray(palette) + L",\n";
  text += L"  \"recent_colors\": " + FormatStringArray(recent_colors) + L",\n";

  auto hotkey_line = [](const wchar_t* key, const Hotkey& value, bool last) {
    return L"  \"" + std::wstring(key) + L"\": \"" +
           EscapeJson(FormatHotkey(value.modifiers, value.key)) + (last ? L"\"\n" : L"\",\n");
  };
  text += hotkey_line(L"hotkey_region", hotkey_region, false);
  text += hotkey_line(L"hotkey_monitor", hotkey_monitor, false);
  text += hotkey_line(L"hotkey_window", hotkey_window, false);
  text += hotkey_line(L"hotkey_repeat", hotkey_repeat, true);
  text += L"}\n";

  if (!WriteFileText(path, text)) {
    QC_WARN(L"설정을 저장하지 못했습니다: {}", path);
    return false;
  }
  return true;
}

}  // namespace qc

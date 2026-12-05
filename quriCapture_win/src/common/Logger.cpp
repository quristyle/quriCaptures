#include "common/Logger.h"

#include <windows.h>

#include <atomic>
#include <cstdio>
#include <mutex>

namespace qc {
namespace {

struct LoggerState {
  bool to_console = false;
  std::wstring file_path;
  LogLevel min_level = LogLevel::Info;
  HANDLE file = INVALID_HANDLE_VALUE;
  std::mutex mutex;
};

LoggerState& State() {
  static LoggerState s;
  return s;
}

std::atomic<bool> g_timing_enabled{false};

const wchar_t* LevelTag(LogLevel level) {
  switch (level) {
    case LogLevel::Trace: return L"TRACE";
    case LogLevel::Debug: return L"DEBUG";
    case LogLevel::Info:  return L"INFO ";
    case LogLevel::Warn:  return L"WARN ";
    case LogLevel::Error: return L"ERROR";
  }
  return L"?????";
}

std::wstring TimeStamp() {
  SYSTEMTIME st{};
  GetLocalTime(&st);
  wchar_t buf[32];
  swprintf_s(buf, L"%02u:%02u:%02u.%03u", st.wHour, st.wMinute, st.wSecond, st.wMilliseconds);
  return buf;
}

}  // namespace

void LogInit(bool to_console, std::wstring file_path, LogLevel min_level) {
  LoggerState& s = State();
  std::lock_guard<std::mutex> guard(s.mutex);
  s.to_console = to_console;
  s.min_level = min_level;
  s.file_path = std::move(file_path);

  if (s.to_console) {
    // 콘솔이 없으면(윈도우 서브시스템) 붙이지 않는다.
    if (GetConsoleWindow() != nullptr) {
      SetConsoleOutputCP(CP_UTF8);
    }
  }

  if (!s.file_path.empty()) {
    s.file = CreateFileW(s.file_path.c_str(), FILE_APPEND_DATA, FILE_SHARE_READ, nullptr,
                         OPEN_ALWAYS, FILE_ATTRIBUTE_NORMAL, nullptr);
  }
}

void LogShutdown() {
  LoggerState& s = State();
  std::lock_guard<std::mutex> guard(s.mutex);
  if (s.file != INVALID_HANDLE_VALUE) {
    CloseHandle(s.file);
    s.file = INVALID_HANDLE_VALUE;
  }
}

void LogWrite(LogLevel level, std::wstring_view message) {
  LoggerState& s = State();
  if (level < s.min_level) {
    return;
  }

  std::wstring line;
  line.reserve(message.size() + 32);
  line.append(TimeStamp()).append(L" [").append(LevelTag(level)).append(L"] ")
      .append(message).append(L"\r\n");

  std::lock_guard<std::mutex> guard(s.mutex);

  OutputDebugStringW(line.c_str());

  if (s.to_console) {
    DWORD written = 0;
    HANDLE out = GetStdHandle(level >= LogLevel::Warn ? STD_ERROR_HANDLE : STD_OUTPUT_HANDLE);
    if (out != nullptr && out != INVALID_HANDLE_VALUE) {
      if (GetFileType(out) == FILE_TYPE_CHAR) {
        WriteConsoleW(out, line.c_str(), static_cast<DWORD>(line.size()), &written, nullptr);
      } else {
        // 파이프/리다이렉트: UTF-8로 변환해 기록
        int bytes = WideCharToMultiByte(CP_UTF8, 0, line.c_str(), static_cast<int>(line.size()),
                                        nullptr, 0, nullptr, nullptr);
        if (bytes > 0) {
          std::string utf8(static_cast<size_t>(bytes), '\0');
          WideCharToMultiByte(CP_UTF8, 0, line.c_str(), static_cast<int>(line.size()),
                              utf8.data(), bytes, nullptr, nullptr);
          WriteFile(out, utf8.data(), static_cast<DWORD>(utf8.size()), &written, nullptr);
        }
      }
    }
  }

  if (s.file != INVALID_HANDLE_VALUE) {
    int bytes = WideCharToMultiByte(CP_UTF8, 0, line.c_str(), static_cast<int>(line.size()),
                                    nullptr, 0, nullptr, nullptr);
    if (bytes > 0) {
      std::string utf8(static_cast<size_t>(bytes), '\0');
      WideCharToMultiByte(CP_UTF8, 0, line.c_str(), static_cast<int>(line.size()),
                          utf8.data(), bytes, nullptr, nullptr);
      DWORD written = 0;
      WriteFile(s.file, utf8.data(), static_cast<DWORD>(utf8.size()), &written, nullptr);
    }
  }
}

void SetTimingEnabled(bool enabled) { g_timing_enabled.store(enabled, std::memory_order_relaxed); }

bool IsTimingEnabled() { return g_timing_enabled.load(std::memory_order_relaxed); }

void LogTiming(std::wstring_view label, double elapsed_ms) {
  LogWrite(LogLevel::Info, std::format(L"[TIMING] {:<34} {:8.3f} ms", label, elapsed_ms));
}

}  // namespace qc

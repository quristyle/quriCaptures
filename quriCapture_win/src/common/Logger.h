#pragma once
//
// 경량 로거.
//  - 유휴 비용 0 원칙(성능예산 6.3-④)에 따라 백그라운드 스레드를 두지 않는다.
//  - 기본은 OutputDebugString + (옵션) 콘솔 + (옵션) 파일.
//
#include <format>
#include <string>
#include <string_view>

namespace qc {

enum class LogLevel { Trace, Debug, Info, Warn, Error };

// 콘솔 출력 여부, 파일 경로(비우면 파일 기록 안 함), 최소 레벨을 설정한다.
void LogInit(bool to_console, std::wstring file_path, LogLevel min_level = LogLevel::Info);
void LogShutdown();

void LogWrite(LogLevel level, std::wstring_view message);

// 구간 측정 기록 (Stopwatch/ScopedTimer가 호출)
void SetTimingEnabled(bool enabled);
bool IsTimingEnabled();
void LogTiming(std::wstring_view label, double elapsed_ms);

}  // namespace qc

#define QC_TRACE(...) ::qc::LogWrite(::qc::LogLevel::Trace, std::format(__VA_ARGS__))
#define QC_DEBUG(...) ::qc::LogWrite(::qc::LogLevel::Debug, std::format(__VA_ARGS__))
#define QC_INFO(...) ::qc::LogWrite(::qc::LogLevel::Info, std::format(__VA_ARGS__))
#define QC_WARN(...) ::qc::LogWrite(::qc::LogLevel::Warn, std::format(__VA_ARGS__))
#define QC_ERROR(...) ::qc::LogWrite(::qc::LogLevel::Error, std::format(__VA_ARGS__))

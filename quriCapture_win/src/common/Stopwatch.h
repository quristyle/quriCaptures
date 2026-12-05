#pragma once
//
// QPC 기반 경량 계측기. 성능 예산(docs/ARCHITECTURE.md 6.4) 측정용.
// Release 빌드에서도 살아 있으며, 기록 여부는 Logger의 타이밍 플래그로 제어한다.
//
#include <windows.h>

#include <string>

#include "common/Logger.h"

namespace qc {

class Stopwatch {
 public:
  Stopwatch() {
    QueryPerformanceFrequency(&freq_);
    Reset();
  }

  void Reset() { QueryPerformanceCounter(&start_); }

  double ElapsedMs() const {
    LARGE_INTEGER now{};
    QueryPerformanceCounter(&now);
    return static_cast<double>(now.QuadPart - start_.QuadPart) * 1000.0 /
           static_cast<double>(freq_.QuadPart);
  }

 private:
  LARGE_INTEGER freq_{};
  LARGE_INTEGER start_{};
};

// 스코프를 벗어날 때 소요 시간을 기록한다.
class ScopedTimer {
 public:
  explicit ScopedTimer(std::wstring label) : label_(std::move(label)) {}

  ~ScopedTimer() {
    if (IsTimingEnabled()) {
      LogTiming(label_, sw_.ElapsedMs());
    }
  }

  ScopedTimer(const ScopedTimer&) = delete;
  ScopedTimer& operator=(const ScopedTimer&) = delete;

  double ElapsedMs() const { return sw_.ElapsedMs(); }

 private:
  std::wstring label_;
  Stopwatch sw_;
};

}  // namespace qc

#define QC_TIMER_CONCAT_INNER(a, b) a##b
#define QC_TIMER_CONCAT(a, b) QC_TIMER_CONCAT_INNER(a, b)
#define QC_TIMER(label) ::qc::ScopedTimer QC_TIMER_CONCAT(qc_timer_, __LINE__)(label)

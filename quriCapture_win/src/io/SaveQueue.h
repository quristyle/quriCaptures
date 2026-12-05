#pragma once

#include <windows.h>

#include <condition_variable>
#include <deque>
#include <mutex>
#include <string>
#include <thread>

#include "capture/CaptureTypes.h"
#include "io/ImageEncoder.h"

namespace qc {

// 저장 완료 알림. owner 창에 PostMessage로 전달되며,
// lParam은 new로 만든 SaveResult* 이므로 받는 쪽이 delete 한다.
struct SaveResult {
  bool ok = false;
  std::wstring path;
  double elapsed_ms = 0.0;
};

// ---------------------------------------------------------------------------
// 이미지 인코딩/저장 전용 워커.
//
// 성능예산 6.3-③: PNG 인코딩은 이 앱에서 가장 느린 단계(4K 기준 100~200ms)다.
// UI 스레드에서 하면 캡처 직후 화면이 멈추므로 전부 여기로 넘긴다.
// 스레드는 하나만 쓴다 — 저장은 디스크 순차 작업이라 늘려도 이득이 없다.
// ---------------------------------------------------------------------------
class SaveQueue {
 public:
  ~SaveQueue();

  void Start(HWND owner, UINT completion_message);
  void Stop();

  // image는 move로 가져간다 (복사 금지 — 수십 MB다).
  void Enqueue(CpuImage image, std::wstring path, EncodeOptions options);

 private:
  struct Job {
    CpuImage image;
    std::wstring path;
    EncodeOptions options;
  };

  void Run();

  std::thread worker_;
  std::mutex mutex_;
  std::condition_variable signal_;
  std::deque<Job> jobs_;
  HWND owner_ = nullptr;
  UINT completion_message_ = 0;
  bool stopping_ = false;
};

}  // namespace qc

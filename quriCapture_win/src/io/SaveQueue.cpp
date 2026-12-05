#include "io/SaveQueue.h"

#include "common/Logger.h"
#include "common/Stopwatch.h"
#include "io/FileNamer.h"

namespace qc {

SaveQueue::~SaveQueue() { Stop(); }

void SaveQueue::Start(HWND owner, UINT completion_message) {
  if (worker_.joinable()) {
    return;
  }
  owner_ = owner;
  completion_message_ = completion_message;
  stopping_ = false;
  worker_ = std::thread([this]() { Run(); });
}

void SaveQueue::Stop() {
  if (!worker_.joinable()) {
    return;
  }
  {
    std::lock_guard<std::mutex> lock(mutex_);
    stopping_ = true;
  }
  signal_.notify_all();
  worker_.join();
}

void SaveQueue::Enqueue(CpuImage image, std::wstring path, EncodeOptions options) {
  {
    std::lock_guard<std::mutex> lock(mutex_);
    jobs_.push_back(Job{std::move(image), std::move(path), options});
  }
  signal_.notify_one();
}

void SaveQueue::Run() {
  // 저장 스레드는 UI보다 낮은 우선순위로 둔다 — 캡처 응답성이 먼저다.
  SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL);

  while (true) {
    Job job;
    {
      std::unique_lock<std::mutex> lock(mutex_);
      signal_.wait(lock, [this]() { return stopping_ || !jobs_.empty(); });
      if (jobs_.empty()) {
        if (stopping_) {
          return;
        }
        continue;
      }
      job = std::move(jobs_.front());
      jobs_.pop_front();
    }

    const size_t slash = job.path.find_last_of(L'\\');
    if (slash != std::wstring::npos) {
      EnsureDirectory(job.path.substr(0, slash));
    }

    Stopwatch watch;
    const bool ok = SaveImage(job.image, job.path, job.options);
    const double elapsed = watch.ElapsedMs();

    if (ok) {
      QC_INFO(L"저장 완료 ({:.0f} ms): {}", elapsed, job.path);
    } else {
      QC_ERROR(L"저장 실패: {}", job.path);
    }

    if (owner_ != nullptr && completion_message_ != 0) {
      auto* result = new SaveResult{ok, job.path, elapsed};
      if (!PostMessageW(owner_, completion_message_, 0, reinterpret_cast<LPARAM>(result))) {
        delete result;
      }
    }
  }
}

}  // namespace qc

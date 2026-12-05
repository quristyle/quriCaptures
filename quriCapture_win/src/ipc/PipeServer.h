#pragma once

#include <windows.h>

#include <atomic>
#include <functional>
#include <string>
#include <thread>

#include "ipc/IpcProtocol.h"

namespace qc {

// ---------------------------------------------------------------------------
// 전문을 받는 명명 파이프 서버.
//
// 한 번에 한 클라이언트만 받는다(직렬). 캡처는 사람이 단축키를 누를 때만
// 일어나므로 동시 접속을 고민할 이유가 없고, 직렬로 받으면 핸들러 안에서
// 경쟁을 신경 쓰지 않아도 된다.
//
// 바이트 모드로 연다. 메시지 모드는 전문이 파이프 버퍼보다 크면
// ERROR_MORE_DATA로 쪼개져 오는데, 여기서 오가는 것은 수십 MB짜리 픽셀이라
// 어차피 길이를 보고 끝까지 읽어야 한다. 그럴 바에는 헤더가 말한 만큼
// 정확히 읽는 편이 단순하다.
//
// 핸들러는 서버 스레드에서 불린다. UI를 건드리려면 PostMessage로 넘겨야 한다.
// 돌려주는 값이 보낸 쪽으로 간다 — false면 보낸 쪽의 전송이 실패로 끝난다.
// ---------------------------------------------------------------------------
class PipeServer {
 public:
  using Handler = std::function<bool(IpcMessage&)>;

  ~PipeServer();

  PipeServer() = default;
  PipeServer(const PipeServer&) = delete;
  PipeServer& operator=(const PipeServer&) = delete;

  // 같은 이름의 서버가 이미 있으면 false를 돌려준다
  // (FILE_FLAG_FIRST_PIPE_INSTANCE — 단일 인스턴스 보장을 겸한다).
  bool Start(std::wstring name, Handler handler);
  void Stop();

  bool Running() const { return running_.load(std::memory_order_acquire); }
  const std::wstring& Name() const { return name_; }

 private:
  void Run(HANDLE first_instance);

  std::wstring name_;
  Handler handler_;
  std::thread thread_;
  std::atomic<bool> running_{false};
};

}  // namespace qc

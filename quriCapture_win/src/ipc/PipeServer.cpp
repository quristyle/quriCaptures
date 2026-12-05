#include "ipc/PipeServer.h"

#include <new>

#include "common/Logger.h"

namespace qc {
namespace {

// 파이프 버퍼. 이 값이 작아도 전송은 되지만(커널이 흐름을 끊어 준다) 27MB를
// 64KB씩 끊어 나르면 커널 전환이 400번 넘게 생긴다. 1MB로 잡아 두면 왕복이
// 30분의 1로 줄어든다. 커널 비페이지드 풀을 쓰는 값이므로 더 키우지는 않는다.
constexpr DWORD kPipeBuffer = 1024 * 1024;

HANDLE CreateInstance(const std::wstring& name, bool first) {
  DWORD flags = PIPE_ACCESS_DUPLEX;
  if (first) {
    flags |= FILE_FLAG_FIRST_PIPE_INSTANCE;
  }
  // 보안 기술자를 주지 않으면 만든 프로세스의 토큰 기본 DACL이 붙는다.
  // 결과적으로 같은 사용자(와 SYSTEM)만 열 수 있다 — 우리가 원하는 범위다.
  return CreateNamedPipeW(name.c_str(), flags,
                          PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT,
                          PIPE_UNLIMITED_INSTANCES, kPipeBuffer, kPipeBuffer,
                          /*nDefaultTimeOut=*/0, nullptr);
}

// 바이트 모드라 한 번에 다 오지 않는다. 받을 만큼 다 받을 때까지 돈다.
bool ReadExactly(HANDLE pipe, void* buffer, size_t bytes) {
  auto* cursor = static_cast<uint8_t*>(buffer);
  size_t left = bytes;
  while (left > 0) {
    const DWORD chunk = static_cast<DWORD>(left > 0x10000000u ? 0x10000000u : left);
    DWORD read = 0;
    if (!ReadFile(pipe, cursor, chunk, &read, nullptr) || read == 0) {
      return false;
    }
    cursor += read;
    left -= read;
  }
  return true;
}

}  // namespace

PipeServer::~PipeServer() { Stop(); }

bool PipeServer::Start(std::wstring name, Handler handler) {
  if (running_.load(std::memory_order_acquire)) {
    return false;
  }
  name_ = std::move(name);
  handler_ = std::move(handler);

  // 첫 인스턴스는 스레드를 띄우기 전에 여기서 만든다. 이미 같은 이름의
  // 서버가 있으면 ERROR_ACCESS_DENIED로 거절당하는데, 그 사실을 호출자가
  // 곧바로 알아야 "이미 떠 있다"를 판단할 수 있다.
  HANDLE first = CreateInstance(name_, /*first=*/true);
  if (first == INVALID_HANDLE_VALUE) {
    QC_WARN(L"파이프 서버를 열지 못했습니다: {} (오류 {})", name_, GetLastError());
    return false;
  }

  running_.store(true, std::memory_order_release);
  thread_ = std::thread([this, first]() { Run(first); });
  QC_INFO(L"파이프 서버 시작 — {}", name_);
  return true;
}

void PipeServer::Stop() {
  if (!running_.exchange(false, std::memory_order_acq_rel)) {
    if (thread_.joinable()) {
      thread_.join();
    }
    return;
  }

  // ConnectNamedPipe에서 자고 있는 스레드를 깨우는 가장 단순한 방법은 우리가
  // 직접 한 번 접속해 주는 것이다. 오버랩드 I/O와 취소 처리를 들이지 않아도
  // 되고, 깨어난 서버는 running_가 false인 것을 보고 그대로 빠져나간다.
  HANDLE waker = CreateFileW(name_.c_str(), GENERIC_READ | GENERIC_WRITE, 0, nullptr,
                             OPEN_EXISTING, 0, nullptr);
  if (waker != INVALID_HANDLE_VALUE) {
    CloseHandle(waker);
  }

  if (thread_.joinable()) {
    thread_.join();
  }
  QC_INFO(L"파이프 서버 종료 — {}", name_);
}

void PipeServer::Run(HANDLE first_instance) {
  HANDLE pipe = first_instance;

  while (true) {
    if (pipe == INVALID_HANDLE_VALUE) {
      pipe = CreateInstance(name_, /*first=*/false);
      if (pipe == INVALID_HANDLE_VALUE) {
        QC_ERROR(L"파이프 인스턴스 생성 실패 — {} (오류 {})", name_, GetLastError());
        break;
      }
    }

    // 클라이언트가 CreateFile과 ConnectNamedPipe 사이에 먼저 붙어 버리면
    // ERROR_PIPE_CONNECTED가 난다. 실패가 아니라 이미 붙었다는 뜻이다.
    const BOOL connected = ConnectNamedPipe(pipe, nullptr);
    if (!connected && GetLastError() != ERROR_PIPE_CONNECTED) {
      DisconnectNamedPipe(pipe);
      if (!running_.load(std::memory_order_acquire)) {
        break;
      }
      // 여기까지 오는 경우는 드물다. 원인이 사라지지 않는 종류라면 꽉 찬
      // 반복문이 CPU 한 코어를 먹으므로 한 박자 쉬어 간다.
      Sleep(50);
      continue;
    }

    if (!running_.load(std::memory_order_acquire)) {
      break;  // Stop()이 깨우려고 붙은 것이다
    }

    IpcMessage message;
    bool handled = false;
    // 헤더조차 못 읽었으면 보낸 쪽도 이미 사라진 것이다. 답을 보낼 상대가
    // 없으므로 그 경우만 따로 둔다.
    bool answerable = true;

    if (!ReadExactly(pipe, &message.header, sizeof(message.header))) {
      QC_WARN(L"전문 헤더를 읽지 못했습니다 — {}", name_);
      answerable = false;
    } else if (message.header.magic != kIpcMagic) {
      QC_WARN(L"전문 매직이 다릅니다 (0x{:08X})", message.header.magic);
    } else if (message.header.version != kIpcVersion) {
      QC_WARN(L"전문 버전이 다릅니다 (받은 {}, 아는 {}) — 두 exe의 빌드가 어긋났습니다",
              message.header.version, kIpcVersion);
    } else if (message.header.payload_bytes > kIpcMaxPayload) {
      QC_WARN(L"전문이 너무 큽니다 ({} 바이트)", message.header.payload_bytes);
    } else {
      bool read_ok = true;
      if (message.header.payload_bytes > 0) {
        try {
          message.payload.resize(message.header.payload_bytes);
        } catch (const std::bad_alloc&) {
          QC_ERROR(L"전문 버퍼를 잡지 못했습니다 ({} 바이트)", message.header.payload_bytes);
          read_ok = false;
        }
        if (read_ok) {
          read_ok = ReadExactly(pipe, message.payload.data(), message.payload.size());
          if (!read_ok) {
            QC_WARN(L"전문 본문이 중간에 끊겼습니다 — 보낸 쪽이 죽었을 수 있습니다");
            answerable = false;
          }
        }
      }
      if (read_ok) {
        handled = handler_ ? handler_(message) : true;
      }
    }

    if (answerable) {
      // 보낸 쪽이 이 한 바이트를 기다리고 있다. 이것이 "받았다"의 정의다.
      const uint8_t answer = handled ? kIpcAck : kIpcNak;
      DWORD written = 0;
      WriteFile(pipe, &answer, 1, &written, nullptr);
      FlushFileBuffers(pipe);
    }
    DisconnectNamedPipe(pipe);

    if (!running_.load(std::memory_order_acquire)) {
      break;
    }
    // 같은 인스턴스를 재사용한다 — 새로 만드는 사이에 생기는 빈틈이 없다.
  }

  if (pipe != INVALID_HANDLE_VALUE) {
    DisconnectNamedPipe(pipe);
    CloseHandle(pipe);
  }
}

}  // namespace qc

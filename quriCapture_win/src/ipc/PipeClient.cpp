#include "ipc/PipeClient.h"

#include "common/Logger.h"

namespace qc {
namespace {

// 다른 캡처가 먼저 붙어 있으면 ERROR_PIPE_BUSY가 난다. 앞선 전송이 수십 MB를
// 나르는 중일 수 있으므로 넉넉히 기다린다.
constexpr DWORD kBusyWaitMs = 3000;

bool WriteAll(HANDLE pipe, const void* buffer, size_t bytes) {
  const auto* cursor = static_cast<const uint8_t*>(buffer);
  size_t left = bytes;
  while (left > 0) {
    const DWORD chunk = static_cast<DWORD>(left > 0x10000000u ? 0x10000000u : left);
    DWORD written = 0;
    if (!WriteFile(pipe, cursor, chunk, &written, nullptr) || written == 0) {
      return false;
    }
    cursor += written;
    left -= written;
  }
  return true;
}

HANDLE Connect(const std::wstring& name) {
  for (int attempt = 0; attempt < 2; ++attempt) {
    HANDLE pipe = CreateFileW(name.c_str(), GENERIC_READ | GENERIC_WRITE, 0, nullptr,
                              OPEN_EXISTING, 0, nullptr);
    if (pipe != INVALID_HANDLE_VALUE) {
      return pipe;
    }
    if (GetLastError() != ERROR_PIPE_BUSY) {
      return INVALID_HANDLE_VALUE;
    }
    if (!WaitNamedPipeW(name.c_str(), kBusyWaitMs)) {
      return INVALID_HANDLE_VALUE;
    }
  }
  return INVALID_HANDLE_VALUE;
}

}  // namespace

bool SendIpcMessage(const std::wstring& pipe_name, IpcHeader header, const void* payload,
                    size_t payload_bytes, const IpcConnected& on_connect) {
  if (payload == nullptr) {
    payload_bytes = 0;
  }
  if (payload_bytes > kIpcMaxPayload) {
    QC_ERROR(L"보낼 전문이 상한을 넘습니다 ({} 바이트)", payload_bytes);
    return false;
  }

  header.magic = kIpcMagic;
  header.version = kIpcVersion;
  header.payload_bytes = static_cast<uint32_t>(payload_bytes);

  HANDLE pipe = Connect(pipe_name);
  if (pipe == INVALID_HANDLE_VALUE) {
    return false;
  }

  if (on_connect) {
    // 받는 쪽 PID. 편집 창이 전면으로 나올 수 있게 AllowSetForegroundWindow에
    // 넘길 값이다 — 포그라운드 권한은 지금 그것을 쥔 프로세스만 넘겨줄 수 있다.
    DWORD server_pid = 0;
    if (!GetNamedPipeServerProcessId(pipe, &server_pid)) {
      server_pid = 0;
    }
    on_connect(server_pid);
  }

  bool ok = WriteAll(pipe, &header, sizeof(header));
  if (ok && payload_bytes > 0) {
    ok = WriteAll(pipe, payload, payload_bytes);
  }
  if (ok) {
    // 저쪽이 다 읽고 처리했다는 한 바이트를 기다린다. 이걸 빼고 바로 닫으면
    // "보냈는데 안 떴다"는 상황을 구분할 수 없다.
    uint8_t answer = 0;
    DWORD read = 0;
    ok = ReadFile(pipe, &answer, 1, &read, nullptr) && read == 1;
    if (ok && answer != kIpcAck) {
      QC_WARN(L"받는 쪽이 전문을 거절했습니다 — {} (0x{:02X})", pipe_name, answer);
      ok = false;
    }
  }
  if (!ok) {
    QC_WARN(L"전문 전송 실패 — {} (오류 {})", pipe_name, GetLastError());
  }

  CloseHandle(pipe);
  return ok;
}

bool IpcServerAlive(const std::wstring& pipe_name) {
  if (WaitNamedPipeW(pipe_name.c_str(), 0)) {
    return true;
  }
  // 다른 클라이언트가 쓰는 중이어도 서버는 살아 있는 것이다.
  return GetLastError() == ERROR_SEM_TIMEOUT;
}

}  // namespace qc

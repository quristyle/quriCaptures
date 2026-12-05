#pragma once

#include <windows.h>

#include <cstddef>
#include <functional>
#include <string>

#include "ipc/IpcProtocol.h"

namespace qc {

// 접속이 되자마자, 본문을 쓰기 전에 불린다. 받는 쪽 PID를 넘겨 준다.
//
// 쓰기 전이어야 하는 이유가 있다. 편집 프로세스가 창을 전면으로 끌어올리려면
// 우리가 AllowSetForegroundWindow로 권한을 넘겨 주어야 하는데, 다 보낸 뒤에
// 넘기면 저쪽이 먼저 SetForegroundWindow를 불러 놓쳐 버린다.
using IpcConnected = std::function<void(DWORD server_pid)>;

// 전문 한 건을 보낸다.
//
// 서버가 다 읽을 때까지 기다린 뒤에 돌아온다(FlushFileBuffers). 즉 true는
// "보냈다"가 아니라 "저쪽이 받았다"는 뜻이다 — 편집 창을 띄우지 못했을 때
// 캡처를 평소 경로로 되돌리려면 이 구분이 정확해야 한다.
//
// payload_bytes가 0이면 payload는 무시한다. header.payload_bytes는 이 함수가
// 채워 넣으므로 호출자가 맞출 필요 없다.
bool SendIpcMessage(const std::wstring& pipe_name, IpcHeader header, const void* payload,
                    size_t payload_bytes, const IpcConnected& on_connect = {});

// 서버가 떠 있는지만 본다 (전문을 보내지 않는다).
bool IpcServerAlive(const std::wstring& pipe_name);

}  // namespace qc

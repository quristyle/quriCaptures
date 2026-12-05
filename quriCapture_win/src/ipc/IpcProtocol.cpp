#include "ipc/IpcProtocol.h"

#include <windows.h>

#include <format>

namespace qc {
namespace {

// 같은 PC에 두 사람이 동시에 로그인해 있을 수 있다(원격 데스크톱, 빠른 사용자
// 전환). 세션 번호를 이름에 넣어 서로의 편집 창을 건드리지 않게 한다.
DWORD SessionId() {
  DWORD session = 0;
  if (!ProcessIdToSessionId(GetCurrentProcessId(), &session)) {
    session = 0;
  }
  return session;
}

}  // namespace

std::wstring IpcMessage::Text() const {
  const size_t bytes = static_cast<size_t>(header.text_chars) * sizeof(wchar_t);
  if (bytes == 0 || bytes > payload.size()) {
    return {};
  }
  return std::wstring(reinterpret_cast<const wchar_t*>(payload.data()), header.text_chars);
}

const uint8_t* IpcMessage::Pixels() const {
  const size_t offset = static_cast<size_t>(header.text_chars) * sizeof(wchar_t);
  if (offset >= payload.size()) {
    return nullptr;
  }
  return payload.data() + offset;
}

size_t IpcMessage::PixelBytes() const {
  const size_t offset = static_cast<size_t>(header.text_chars) * sizeof(wchar_t);
  if (offset >= payload.size()) {
    return 0;
  }
  return payload.size() - offset;
}

std::wstring EditorPipeName() {
  return std::format(L"\\\\.\\pipe\\quriCapture.editor.{}", SessionId());
}

std::wstring AppPipeName() {
  return std::format(L"\\\\.\\pipe\\quriCapture.app.{}", SessionId());
}

std::wstring EditorInstanceMutexName() {
  // Local\ 은 세션 안에서만 보이는 이름공간이다. 세션 번호를 따로 붙이지
  // 않아도 세션마다 다른 뮤텍스가 된다.
  return L"Local\\quriCapture.Editor.SingleInstance";
}

}  // namespace qc

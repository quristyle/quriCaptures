#include "app/EditorClient.h"

#include <cstring>
#include <new>
#include <vector>

#include "app/Watchdog.h"
#include "common/Logger.h"
#include "common/Stopwatch.h"
#include "ipc/IpcProtocol.h"
#include "ipc/PipeClient.h"

namespace qc {
namespace {

// 편집 프로세스를 띄우고 파이프가 설 때까지 기다리는 한계.
//
// 실측으로는 60~120ms면 선다(정적 CRT라 로더가 할 일이 적고, 파이프 서버는
// D3D 초기화보다 먼저 올라온다). 디스크가 느리거나 백신이 처음 보는 exe를
// 검사하는 경우를 감안해 넉넉히 잡았다. 넘기면 포기하고 평소 경로로 간다.
constexpr DWORD kLaunchWaitMs = 8000;
constexpr DWORD kPollIntervalMs = 25;

}  // namespace

void EditorClient::Attach(HINSTANCE) {
  exe_path_ = SiblingPath(kEditorExeName);
}

bool EditorClient::IsRunning() const {
  HANDLE mutex = OpenMutexW(SYNCHRONIZE, FALSE, EditorInstanceMutexName().c_str());
  if (mutex == nullptr) {
    return false;
  }
  CloseHandle(mutex);
  return true;
}

bool EditorClient::Launch() {
  // 핸들을 물려주지 않고, 프로세스 핸들도 바로 닫는다(keep_handle=false).
  // 그래야 우리가 어떻게 끝나든 편집 창이 끌려 죽지 않는다 — 자세한 이유는
  // 이 파일의 헤더와 app/Watchdog.h의 LaunchSibling 주석에 적어 두었다.
  return LaunchSibling(kEditorExeName, {}, /*keep_handle=*/false).ok;
}

bool EditorClient::Open(const CpuImage& image, const std::wstring& what) {
  if (!image.IsValid()) {
    return false;
  }
  if (exe_path_.empty()) {
    Attach(nullptr);
  }

  const std::wstring pipe = EditorPipeName();
  Stopwatch watch;

  IpcHeader header{};
  header.type = static_cast<uint32_t>(IpcType::OpenImage);
  header.width = image.width;
  header.height = image.height;
  header.stride = image.stride;
  header.text_chars = static_cast<uint32_t>(what.size());

  // [제목][픽셀] 한 벌로 붙여 보낸다. 두 번 나눠 쓰면 중간에 끊겼을 때
  // 받는 쪽이 절반짜리 상태를 들게 된다.
  const size_t text_bytes = what.size() * sizeof(wchar_t);
  std::vector<uint8_t> payload;
  try {
    payload.resize(text_bytes + image.pixels.size());
  } catch (const std::bad_alloc&) {
    QC_ERROR(L"전송 버퍼를 잡지 못했습니다 ({} 바이트)", text_bytes + image.pixels.size());
    return false;
  }
  if (text_bytes > 0) {
    memcpy(payload.data(), what.data(), text_bytes);
  }
  memcpy(payload.data() + text_bytes, image.pixels.data(), image.pixels.size());

  // 두 번까지 시도한다. 마지막 탭을 닫아 편집 프로세스가 접히는 순간과 이
  // 전송이 겹치면 첫 번째가 깨지는데, 그때 바로 포기하면 멀쩡한 캡처가
  // 편집 창 대신 평소 경로로 새어 나간다. 두 번째에는 새 프로세스가 뜬다.
  bool launched = false;
  for (int attempt = 0; attempt < 2; ++attempt) {
    if (!WaitForEditor(pipe, launched)) {
      return false;
    }

    // 편집 창이 다른 창 뒤에 숨은 채 뜨지 않도록, 본문을 보내기 전에
    // 포그라운드 권한부터 넘겨 준다. 지금 그 권한을 쥔 쪽은 방금 오버레이를
    // 닫은 우리다.
    if (SendIpcMessage(pipe, header, payload.data(), payload.size(), [](DWORD server_pid) {
          if (server_pid != 0) {
            AllowSetForegroundWindow(server_pid);
          }
        })) {
      QC_INFO(L"편집 프로세스로 넘김 — {} {}×{} ({:.1f} MB, {:.1f} ms{})", what, image.width,
              image.height, static_cast<double>(image.pixels.size()) / (1024.0 * 1024.0),
              watch.ElapsedMs(), launched ? L", 새로 띄움" : L"");
      return true;
    }
    QC_WARN(L"전송이 깨졌습니다. 편집 프로세스를 다시 띄워 봅니다 ({}/2)", attempt + 1);
    launched = false;
  }
  return false;
}

bool EditorClient::WaitForEditor(const std::wstring& pipe, bool& launched) {
  // 떠 있지 않으면 띄운다. 떠 있는데 파이프만 아직이면(막 시작하는 중이거나
  // 앞선 전송을 처리하는 중이면) 띄우지 않고 기다린다 — 두 번 띄워도 저쪽
  // 뮤텍스가 걸러 내지만, 그 사이 이 캡처를 잃는다.
  const ULONGLONG deadline = GetTickCount64() + kLaunchWaitMs;
  for (;;) {
    if (IpcServerAlive(pipe)) {
      return true;
    }
    if (!launched && !IsRunning()) {
      if (!Launch()) {
        return false;
      }
      launched = true;
    }
    if (GetTickCount64() >= deadline) {
      QC_ERROR(L"편집 프로세스가 {} ms 안에 응답하지 않았습니다", kLaunchWaitMs);
      return false;
    }
    Sleep(kPollIntervalMs);
  }
}

}  // namespace qc

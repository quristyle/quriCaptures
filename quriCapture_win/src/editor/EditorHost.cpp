#include "editor/EditorHost.h"

#include <shlobj.h>

#include <format>
#include <utility>

#include "common/Logger.h"
#include "common/Stopwatch.h"
#include "io/ClipboardWriter.h"
#include "io/FileNamer.h"
#include "io/ImageEncoder.h"
#include "ipc/PipeClient.h"

namespace qc {
namespace {

constexpr wchar_t kWindowClass[] = L"quriCaptureEditorHost";

constexpr UINT kMsgOpenImage = WM_APP + 1;  // lparam = new PendingFrame*
constexpr UINT kMsgSaveDone = WM_APP + 2;   // lparam = new SaveResult*
constexpr UINT kMsgEditorIdle = WM_APP + 3;

constexpr UINT_PTR kTimerQuit = 1;

// 마지막 탭이 닫히고 이만큼 더 기다렸다가 프로세스를 접는다.
//
// 0으로 두면 안 된다. 창을 닫는 그 순간 캡처가 하나 더 날아오는 일이 꽤
// 흔한데(닫고 바로 다시 찍는다), 그때 종료가 먼저 끝나 버리면 그 캡처는
// 편집 창까지 오지 못한다. 사람 눈에 안 보일 만큼만 미룬다.
constexpr UINT kQuitDelayMs = 500;

std::wstring LogFilePath() {
  PWSTR raw = nullptr;
  std::wstring path;
  if (SUCCEEDED(SHGetKnownFolderPath(FOLDERID_LocalAppData, 0, nullptr, &raw)) && raw) {
    path = raw;
    path += L"\\quriCapture";
    EnsureDirectory(path);
    // 캡처 쪽과 다른 파일에 쓴다. 두 프로세스가 같은 파일을 열면 줄이 섞이고,
    // 무엇보다 한쪽이 파일을 잠그면 다른 쪽 로그가 통째로 사라진다.
    path += L"\\quriEditor.log";
  }
  if (raw != nullptr) {
    CoTaskMemFree(raw);
  }
  return path;
}

// 파이프 스레드 → UI 스레드로 넘기는 꾸러미. 받는 쪽이 delete 한다.
struct PendingFrame {
  CpuImage image;
  std::wstring what;
};

std::wstring FileNameOf(const std::wstring& path) {
  const size_t slash = path.find_last_of(L"\\/");
  return slash == std::wstring::npos ? path : path.substr(slash + 1);
}

}  // namespace

// ---------------------------------------------------------------------------

int EditorHost::Run(HINSTANCE instance) {
  Stopwatch boot;
  instance_ = instance;

  LogInit(/*to_console=*/false, LogFilePath(), LogLevel::Info);
  QC_INFO(L"==== quriEditor 시작 (PID {}) ====", GetCurrentProcessId());

  settings_.Load();

  if (!CreateHostWindow(instance)) {
    return 1;
  }

  // 파이프 서버를 D3D보다 먼저 올린다. 캡처 쪽은 파이프가 서는 순간부터
  // 이미지를 밀어 넣을 수 있고, 그 전송(수십 ms)과 D3D 초기화(실측 227ms)가
  // 겹쳐 돌아야 첫 편집 창이 빨리 뜬다.
  const bool served = server_.Start(EditorPipeName(), [this](IpcMessage& message) -> bool {
    switch (message.Type()) {
      case IpcType::Ping:
        return true;
      case IpcType::OpenImage: {
        const size_t expected =
            static_cast<size_t>(message.header.stride) * message.header.height;
        if (message.header.width == 0 || message.header.height == 0 || expected == 0 ||
            message.PixelBytes() < expected) {
          QC_WARN(L"이미지 전문이 앞뒤가 안 맞습니다 ({}×{}, stride {}, 픽셀 {} 바이트)",
                  message.header.width, message.header.height, message.header.stride,
                  message.PixelBytes());
          return false;
        }
        auto* frame = new PendingFrame{};
        frame->what = message.Text();
        frame->image.width = message.header.width;
        frame->image.height = message.header.height;
        frame->image.stride = message.header.stride;
        frame->image.pixels.assign(message.Pixels(), message.Pixels() + expected);
        // UI 스레드로 넘긴다. 창을 만드는 일은 거기서만 할 수 있다.
        // 여기까지 되면 보낸 쪽에 "받았다"고 답한다 — 창이 실제로 뜨는 것은
        // 그다음이지만, 이미지는 이미 우리 것이므로 저쪽이 되돌릴 일은 없다.
        if (!PostMessageW(hwnd_, kMsgOpenImage, 0, reinterpret_cast<LPARAM>(frame))) {
          QC_ERROR(L"이미지를 UI 스레드로 넘기지 못했습니다");
          delete frame;
          return false;
        }
        return true;
      }
      default:
        QC_WARN(L"모르는 전문 종류 {}", message.header.type);
        return false;
    }
  });
  if (!served) {
    // 다른 편집 프로세스가 이미 파이프를 쥐고 있다. 단일 인스턴스 뮤텍스가
    // 먼저 걸러 내므로 여기까지 오는 일은 드물지만, 경주에서 졌다면 물러난다.
    QC_WARN(L"편집 프로세스가 이미 떠 있습니다. 물러납니다");
    return 0;
  }

  d3d_thread_ = std::thread([this]() { d3d_ok_ = d3d_.Initialize(); });
  saves_.Start(hwnd_, kMsgSaveDone);

  QC_INFO(L"편집 프로세스 준비 완료 — {:.1f} ms", boot.ElapsedMs());

  MSG message{};
  while (GetMessageW(&message, nullptr, 0, 0) > 0) {
    TranslateMessage(&message);
    DispatchMessageW(&message);
  }

  // 파이프를 먼저 닫는다. 지금부터 오는 캡처는 "편집 프로세스 없음"으로
  // 처리되어 새 프로세스가 뜨거나 평소 경로로 간다 — 반쯤 닫힌 우리에게
  // 들어와 사라지는 것보다 낫다.
  server_.Stop();
  saves_.Stop();  // 큐에 남은 저장을 끝까지 쓴 뒤에 돌아온다
  if (d3d_thread_.joinable()) {
    d3d_thread_.join();
  }
  editor_.Shutdown();
  d3d_.Shutdown();

  QC_INFO(L"==== quriEditor 종료 ====");
  LogShutdown();
  return static_cast<int>(message.wParam);
}

bool EditorHost::CreateHostWindow(HINSTANCE instance) {
  WNDCLASSEXW wc{};
  wc.cbSize = sizeof(wc);
  wc.lpfnWndProc = &EditorHost::StaticWndProc;
  wc.hInstance = instance;
  wc.lpszClassName = kWindowClass;
  if (RegisterClassExW(&wc) == 0) {
    QC_ERROR(L"호스트 창 클래스 등록 실패 (오류 {})", GetLastError());
    return false;
  }

  // 보이지 않는 메시지 전용 창. 파이프 스레드가 보낸 이미지와 저장 완료
  // 알림만 받는다. 사용자에게 보이는 것은 EditorWindow가 따로 만든다.
  hwnd_ = CreateWindowExW(0, kWindowClass, L"quriEditor", 0, 0, 0, 0, 0, HWND_MESSAGE, nullptr,
                          instance, this);
  if (hwnd_ == nullptr) {
    QC_ERROR(L"호스트 창 생성 실패 (오류 {})", GetLastError());
    return false;
  }
  return true;
}

LRESULT CALLBACK EditorHost::StaticWndProc(HWND hwnd, UINT message, WPARAM wparam,
                                           LPARAM lparam) {
  EditorHost* self = nullptr;
  if (message == WM_NCCREATE) {
    auto* create = reinterpret_cast<CREATESTRUCTW*>(lparam);
    self = static_cast<EditorHost*>(create->lpCreateParams);
    SetWindowLongPtrW(hwnd, GWLP_USERDATA, reinterpret_cast<LONG_PTR>(self));
    self->hwnd_ = hwnd;
  } else {
    self = reinterpret_cast<EditorHost*>(GetWindowLongPtrW(hwnd, GWLP_USERDATA));
  }
  if (self != nullptr) {
    return self->HandleMessage(message, wparam, lparam);
  }
  return DefWindowProcW(hwnd, message, wparam, lparam);
}

LRESULT EditorHost::HandleMessage(UINT message, WPARAM wparam, LPARAM lparam) {
  switch (message) {
    case kMsgOpenImage: {
      auto* frame = reinterpret_cast<PendingFrame*>(lparam);
      if (frame != nullptr) {
        OnOpenImage(frame->image, frame->what);
        delete frame;
      }
      return 0;
    }

    case kMsgEditorIdle:
      // 마지막 탭이 닫혔다. 곧바로 접지 않고 한 박자 둔다 (kQuitDelayMs).
      quitting_ = true;
      SetTimer(hwnd_, kTimerQuit, kQuitDelayMs, nullptr);
      return 0;

    case WM_TIMER:
      if (wparam == kTimerQuit) {
        KillTimer(hwnd_, kTimerQuit);
        if (quitting_ && !editor_.IsOpen()) {
          QC_INFO(L"열린 탭이 없습니다. 편집 프로세스를 접습니다");
          PostQuitMessage(0);
        }
      }
      return 0;

    case kMsgSaveDone: {
      auto* result = reinterpret_cast<SaveResult*>(lparam);
      if (result != nullptr) {
        if (result->ok) {
          QC_INFO(L"저장 완료 — {} ({:.1f} ms)", result->path, result->elapsed_ms);
        } else {
          QC_ERROR(L"저장 실패 — {}", result->path);
          // 편집 창에는 트레이 풍선이 없다. 저장이 실패한 것을 모르고 창을
          // 닫으면 그림이 사라지므로 여기서는 분명히 알린다.
          MessageBoxW(editor_.Hwnd(),
                      (L"파일을 저장하지 못했습니다.\n\n" + result->path).c_str(),
                      L"quriCapture 편집", MB_ICONERROR | MB_OK);
        }
        delete result;
      }
      return 0;
    }

    case WM_DESTROY:
      PostQuitMessage(0);
      return 0;

    default:
      break;
  }
  return DefWindowProcW(hwnd_, message, wparam, lparam);
}

// ---------------------------------------------------------------------------

bool EditorHost::EnsureD3D() {
  if (d3d_bound_) {
    return d3d_ok_;
  }
  Stopwatch wait;
  if (d3d_thread_.joinable()) {
    d3d_thread_.join();
  }
  d3d_bound_ = true;

  if (!d3d_ok_) {
    QC_ERROR(L"그래픽 장치를 초기화하지 못했습니다");
    return false;
  }

  // 창도 D2D 자원도 여기서 만들지 않는다 (성능예산 6.3-⑤).
  // 실제로 편집할 때 EditorWindow가 처음 만든다.
  editor_.Attach(
      d3d_, instance_,
      [this](CpuImage image, const std::wstring& /*what*/, bool clipboard, bool file,
             const std::wstring& path) {
        DeliverImage(std::move(image), clipboard, file, path);
      },
      [this](const EditorWindow::Prefs& prefs) { OnPrefs(prefs); },
      [this]() {
        // 창을 닫는 흐름 한가운데다. 여기서 바로 접으면 EditorWindow가
        // 쓰는 중인 자기 자신을 부수게 되므로 메시지로 미룬다.
        PostMessageW(hwnd_, kMsgEditorIdle, 0, 0);
      });

  QC_INFO(L"GPU 준비 완료 (대기 {:.1f} ms, 어댑터 {})", wait.ElapsedMs(),
          d3d_.AdapterDescription());
  return true;
}

void EditorHost::OnOpenImage(CpuImage& image, const std::wstring& what) {
  // 닫히는 중이었다면 없던 일로 한다. 캡처가 하나 더 들어왔으니 계속 산다.
  quitting_ = false;
  KillTimer(hwnd_, kTimerQuit);

  if (!EnsureD3D()) {
    MessageBoxW(nullptr, L"그래픽 장치를 초기화하지 못해 편집 창을 열 수 없습니다.",
                L"quriCapture 편집", MB_ICONERROR | MB_OK);
    PostQuitMessage(2);
    return;
  }

  // 설정은 받을 때마다 다시 읽는다. 캡처 프로세스의 설정 창에서 저장 폴더나
  // 형식을 바꿨을 수 있고, 그 변경이 다음 편집부터 바로 먹어야 한다.
  settings_.Load();

  MakeOpaque(image);
  if (!editor_.Open(image, settings_)) {
    QC_ERROR(L"편집 창을 열지 못했습니다 — {} {}×{}", what, image.width, image.height);
    MessageBoxW(nullptr, L"편집 창을 열지 못했습니다.", L"quriCapture 편집",
                MB_ICONERROR | MB_OK);
    return;
  }
  QC_INFO(L"편집 창에 올림 — {} {}×{}", what, image.width, image.height);
}

void EditorHost::DeliverImage(CpuImage image, bool clipboard, bool file,
                              const std::wstring& explicit_path) {
  if (!image.IsValid()) {
    return;
  }
  MakeOpaque(image);

  if (clipboard) {
    const HWND owner = editor_.Hwnd() != nullptr ? editor_.Hwnd() : hwnd_;
    if (!CopyImageToClipboard(image, owner)) {
      QC_WARN(L"클립보드 복사 실패");
    }
  }

  if (!file) {
    return;
  }

  EncodeOptions options;
  options.format = settings_.format;
  options.jpeg_quality = settings_.jpeg_quality;

  std::wstring path;
  if (explicit_path.empty()) {
    EnsureDirectory(settings_.save_directory);
    path = BuildCapturePath(settings_.save_directory, settings_.filename_template,
                            settings_.format);
  } else {
    // 사용자가 대화상자에서 직접 고른 경로다. 형식도 그 확장자를 따른다.
    path = explicit_path;
    options.format = FormatFromPath(path);
  }

  QC_INFO(L"저장 예약 — {} ({}×{})", FileNameOf(path), image.width, image.height);
  // 인코딩은 워커로 넘긴다 — 편집 창이 멈추지 않는다 (성능예산 6.3-③).
  saves_.Enqueue(std::move(image), std::move(path), options);
}

namespace {

// 편집 창에서 바꾼 값을 한 덩어리 글로 묶는다.
//
// 전문의 글자 자리에 싣는다. JSON을 쓸 수도 있지만 설정 파서가 이 프로세스에
// 없고(캡처 쪽 것이다) 내부 규약이라, 줄 단위가 만들기도 읽기도 쉽다.
// 로그에 그대로 찍어도 읽힌다는 덤이 있다.
//
// 담지 않은 줄은 "바꾸지 않았다"는 뜻이다 — 굵기만 건드렸는데 팔레트까지
// 덮어쓰면 안 된다.
std::wstring EncodePrefs(const EditorWindow::Prefs& prefs) {
  std::wstring out;
  auto join = [](const std::vector<std::wstring>& items) {
    std::wstring s;
    for (size_t i = 0; i < items.size(); ++i) {
      if (i != 0) {
        s += L',';
      }
      s += items[i];
    }
    return s;
  };
  if (prefs.stroke_smoothing >= 0) {
    out += L"stroke_smoothing=" + std::to_wstring(prefs.stroke_smoothing) + L"\n";
  }
  if (prefs.stroke_thickness >= 0.0f) {
    wchar_t buffer[32]{};
    swprintf_s(buffer, L"%.1f", prefs.stroke_thickness);
    out += std::wstring(L"stroke_thickness=") + buffer + L"\n";
  }
  if (prefs.stroke_alpha >= 0) {
    out += L"stroke_alpha=" + std::to_wstring(prefs.stroke_alpha) + L"\n";
  }
  if (!prefs.palette.empty()) {
    out += L"palette=" + join(prefs.palette) + L"\n";
  }
  if (!prefs.recent_colors.empty()) {
    out += L"recent_colors=" + join(prefs.recent_colors) + L"\n";
  }
  return out;
}

}  // namespace

void EditorHost::OnPrefs(const EditorWindow::Prefs& prefs) {
  if (prefs.stroke_smoothing >= 0) {
    settings_.stroke_smoothing = prefs.stroke_smoothing;
  }
  if (prefs.stroke_thickness >= 0.0f) {
    settings_.stroke_thickness = prefs.stroke_thickness;
  }
  if (prefs.stroke_alpha >= 0) {
    settings_.stroke_alpha = prefs.stroke_alpha;
  }
  if (!prefs.palette.empty()) {
    settings_.palette = prefs.palette;
  }
  if (!prefs.recent_colors.empty()) {
    settings_.recent_colors = prefs.recent_colors;
  }

  const std::wstring text = EncodePrefs(prefs);
  if (text.empty()) {
    return;
  }

  // config.json을 쓰는 쪽은 캡처 프로세스 하나로 둔다. 두 프로세스가 같은
  // 파일을 번갈아 덮어쓰면 나중에 저장한 쪽이 상대의 변경을 지운다.
  IpcHeader header{};
  header.type = static_cast<uint32_t>(IpcType::PrefsUpdate);
  header.value = prefs.stroke_smoothing;  // 예전 캡처 실행 파일과 섞여도 이 하나는 통한다
  header.text_chars = static_cast<uint32_t>(text.size());
  header.payload_bytes = static_cast<uint32_t>(text.size() * sizeof(wchar_t));
  if (SendIpcMessage(AppPipeName(), header, text.data(), text.size() * sizeof(wchar_t))) {
    return;
  }

  // 캡처 프로세스가 없다 — 경쟁할 상대가 없으므로 우리가 직접 쓴다.
  Settings disk;
  disk.Load();
  if (prefs.stroke_smoothing >= 0) disk.stroke_smoothing = prefs.stroke_smoothing;
  if (prefs.stroke_thickness >= 0.0f) disk.stroke_thickness = prefs.stroke_thickness;
  if (prefs.stroke_alpha >= 0) disk.stroke_alpha = prefs.stroke_alpha;
  if (!prefs.palette.empty()) disk.palette = prefs.palette;
  if (!prefs.recent_colors.empty()) disk.recent_colors = prefs.recent_colors;
  disk.ApplyDefaults();
  disk.Save();
  QC_INFO(L"캡처 프로세스가 없어 설정을 직접 저장했습니다");
}

}  // namespace qc

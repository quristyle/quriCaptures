#include "editor/EditorWindow.h"

#include "common/Color.h"
#include "editor/ColorPicker.h"

#include <d2d1helper.h>
#include <shobjidl.h>
#include <windowsx.h>

#include <algorithm>
#include <cmath>
#include <format>
#include <iterator>

#include "app/AppIcon.h"
#include "capture/D3DContext.h"
#include "capture/MonitorEnum.h"
#include "app/HotkeyManager.h"
#include "common/Logger.h"
#include "io/ImageEncoder.h"

namespace qc {
namespace {

constexpr wchar_t kWindowClass[] = L"quriCaptureEditor";

constexpr float kToolbarHeight = 44.0f;
constexpr float kStatusHeight = 24.0f;
constexpr float kButtonSize = 30.0f;
constexpr float kButtonGap = 3.0f;
constexpr float kSwatchSize = 22.0f;
constexpr float kSeparatorWidth = 10.0f;
constexpr float kEdgePad = 8.0f;

// 툴팁은 커서가 잠깐 머문 뒤에 뜬다. 지나가는 길마다 뜨면 방해만 된다.
constexpr UINT_PTR kTooltipTimerId = 1;
constexpr UINT kTooltipDelayMs = 450;

// 번호 스티커가 두 자리를 넘으면 동그라미 안에서 글자가 비어져 나온다.
constexpr int kMaxNumber = 99;

// 자유선 다듬기 슬라이더. 펜·형광펜을 골랐을 때만 툴바에 나온다 — 늘 두기에는
// 툴바가 좁고, 다른 도구에는 아무 의미가 없다.
constexpr float kSliderTrackMax = 110.0f;  // 넉넉할 때의 홈 길이
constexpr float kSliderTrackMin = 56.0f;   // 이보다 좁아지면 슬라이더를 접는다
constexpr float kSliderValueW = 26.0f;     // 숫자 자리 ("100"까지)
constexpr float kThicknessTrackMax = 92.0f;
constexpr float kAlphaTrackMax = 70.0f;
constexpr float kAlphaValueW = 34.0f;      // "100%"까지
constexpr float kSliderKnob = 6.0f;        // 손잡이 반지름

// 슬라이더 옆에 숫자와 함께 붙이는 이름. 숫자만 있으면 무엇의 100인지 모른다.
const wchar_t* SmoothingWord(int value) {
  if (value <= 5) return L"그대로";
  if (value <= 30) return L"약하게";
  if (value <= 60) return L"보통";
  if (value <= 85) return L"많이";
  return L"직선에 가깝게";
}

// 탭 줄.
constexpr float kTabHeight = 30.0f;
constexpr float kTabMaxWidth = 170.0f;
constexpr float kTabMinWidth = 90.0f;

// 탭마다 캡처 이미지를 통째로 들고 있는다. 4K 한 장이 33MB쯤이므로 한없이
// 열어 둘 수는 없다 (성능예산 6.2).
constexpr size_t kMaxTabs = 8;

const D2D1_COLOR_F kToolbarBack{0.118f, 0.118f, 0.133f, 1.0f};
const D2D1_COLOR_F kStatusBack{0.094f, 0.094f, 0.106f, 1.0f};
const D2D1_COLOR_F kIconColor{0.878f, 0.886f, 0.918f, 1.0f};
const D2D1_COLOR_F kIconDim{0.451f, 0.459f, 0.490f, 1.0f};
const D2D1_COLOR_F kAccent{0.231f, 0.510f, 0.965f, 1.0f};
const D2D1_COLOR_F kHover{1.0f, 1.0f, 1.0f, 0.10f};
const D2D1_COLOR_F kActive{0.231f, 0.510f, 0.965f, 0.28f};
const D2D1_COLOR_F kTabStripBack{0.078f, 0.078f, 0.090f, 1.0f};
const D2D1_COLOR_F kTooltipBack{0.153f, 0.157f, 0.180f, 1.0f};
const D2D1_COLOR_F kTooltipEdge{1.0f, 1.0f, 1.0f, 0.16f};

// 커서가 있는 모니터의 작업 영역. 에디터 창을 그 안에 들어가게 잡는다.
Rect WorkAreaRectForCursor() {
  POINT pt{};
  GetCursorPos(&pt);
  HMONITOR monitor = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
  MONITORINFO info{};
  info.cbSize = sizeof(info);
  if (monitor != nullptr && GetMonitorInfoW(monitor, &info)) {
    return Rect::FromRECT(info.rcWork);
  }
  return Rect{0, 0, 1920, 1080};
}

// 견본의 기본 색은 이제 설정이 쥔다 (Settings::DefaultPalette). 칸마다
// 오른쪽 클릭으로 바꿀 수 있게 되면서 여기 박아 둘 이유가 없어졌다.

const float kThickness[] = {2.0f, 4.0f, 7.0f, 11.0f};
constexpr int kThicknessCount = static_cast<int>(std::size(kThickness));

D2D1_RECT_F ToD2D(const Rect& r) {
  return D2D1::RectF(static_cast<float>(r.left), static_cast<float>(r.top),
                     static_cast<float>(r.right), static_cast<float>(r.bottom));
}

bool PointInRect(const Rect& r, D2D1_POINT_2F p) {
  return p.x >= r.left && p.x < r.right && p.y >= r.top && p.y < r.bottom;
}

ShapeKind KindForTool(Tool tool) {
  switch (tool) {
    case Tool::Rectangle: return ShapeKind::Rectangle;
    case Tool::Ellipse: return ShapeKind::Ellipse;
    case Tool::Line: return ShapeKind::Line;
    case Tool::Arrow: return ShapeKind::Arrow;
    case Tool::Pen: return ShapeKind::Pen;
    case Tool::Highlighter: return ShapeKind::Highlighter;
    case Tool::Text: return ShapeKind::Text;
    case Tool::Number: return ShapeKind::Number;
    case Tool::Mosaic: return ShapeKind::Mosaic;
    case Tool::Blur: return ShapeKind::Blur;
    default: break;
  }
  return ShapeKind::Rectangle;
}

const wchar_t* ToolName(Tool tool) {
  switch (tool) {
    case Tool::Select: return L"선택";
    case Tool::Rectangle: return L"사각형";
    case Tool::FilledRectangle: return L"채운 사각형";
    case Tool::Ellipse: return L"타원";
    case Tool::FilledEllipse: return L"채운 타원";
    case Tool::Line: return L"직선";
    case Tool::Arrow: return L"화살표";
    case Tool::Pen: return L"펜";
    case Tool::Highlighter: return L"형광펜";
    case Tool::Text: return L"텍스트";
    case Tool::Number: return L"번호";
    case Tool::Mosaic: return L"모자이크";
    case Tool::Blur: return L"블러";
    case Tool::Crop: return L"자르기";
  }
  return L"";
}

// 속을 채워 그리는 도구인지.
bool IsFilledTool(Tool tool) {
  return tool == Tool::FilledRectangle || tool == Tool::FilledEllipse;
}

// 같은 도형의 "테두리 ⇄ 채우기" 짝. 같은 키를 다시 누르면 넘어간다 —
// 키를 더 쓰지 않고도 네 가지에 다 닿는다.
Tool FillCounterpart(Tool tool) {
  switch (tool) {
    case Tool::Rectangle: return Tool::FilledRectangle;
    case Tool::FilledRectangle: return Tool::Rectangle;
    case Tool::Ellipse: return Tool::FilledEllipse;
    case Tool::FilledEllipse: return Tool::Ellipse;
    default: break;
  }
  return tool;
}

Tool ToolForItem(ToolbarItem item, bool& is_tool) {
  is_tool = true;
  switch (item) {
    case ToolbarItem::ToolSelect: return Tool::Select;
    case ToolbarItem::ToolRectangle: return Tool::Rectangle;
    case ToolbarItem::ToolFilledRectangle: return Tool::FilledRectangle;
    case ToolbarItem::ToolEllipse: return Tool::Ellipse;
    case ToolbarItem::ToolFilledEllipse: return Tool::FilledEllipse;
    case ToolbarItem::ToolLine: return Tool::Line;
    case ToolbarItem::ToolArrow: return Tool::Arrow;
    case ToolbarItem::ToolPen: return Tool::Pen;
    case ToolbarItem::ToolHighlighter: return Tool::Highlighter;
    case ToolbarItem::ToolText: return Tool::Text;
    case ToolbarItem::ToolNumber: return Tool::Number;
    case ToolbarItem::ToolMosaic: return Tool::Mosaic;
    case ToolbarItem::ToolBlur: return Tool::Blur;
    case ToolbarItem::ToolCrop: return Tool::Crop;
    default: break;
  }
  is_tool = false;
  return Tool::Select;
}


// 견본 칸의 자리 이름. 색은 바뀔 수 있으므로 "무슨 색"이 아니라 몇 번
// 칸인지를 말해 준다 — 툴팁에는 실제 색의 16진값을 같이 적는다.
const wchar_t* kPaletteNames[] = {L"색 1", L"색 2", L"색 3", L"색 4",
                                  L"색 5", L"색 6", L"색 7", L"색 8"};
static_assert(std::size(kPaletteNames) == static_cast<size_t>(kPaletteSlots),
              "색 이름 개수가 팔레트와 맞지 않습니다");

// 툴바 설명. 제목은 이름과 단축키, 둘째 줄은 그 버튼이 실제로 하는 일이다.
// 아이콘만 봐서는 모자이크와 블러처럼 헷갈리는 짝이 있어서 둘째 줄이 필요하다.
//
// 단축키를 글자로 박아 두지 않고 조합으로 들고 다니는 이유가 있다. 사용자가
// 전역 단축키로 같은 조합을 잡아 두면 그 키는 에디터까지 오지 않는다. 그때는
// 설명에서 빼야 한다 — 눌러도 안 되는 키를 알려 주는 쪽이 아무 말 없는 것보다 나쁘다.
struct TipText {
  std::wstring title;
  std::wstring detail;
  uint32_t modifiers = 0;
  uint32_t key = 0;
};

// 전역 단축키가 이 조합을 선점했는가.
bool TakenByGlobalHotkey(const Settings& settings, uint32_t modifiers, uint32_t key) {
  if (key == 0) {
    return false;
  }
  const Hotkey chord{modifiers, key};
  return settings.hotkey_region == chord || settings.hotkey_monitor == chord ||
         settings.hotkey_window == chord || settings.hotkey_repeat == chord;
}

TipText TipFor(ToolbarItem item, int index, int next_number) {
  switch (item) {
    case ToolbarItem::ToolSelect:
      return {L"선택", L"주석을 고르고 옮기거나 크기를 바꿉니다", 0, 'V'};
    case ToolbarItem::ToolRectangle:
      return {L"사각형", L"끌어서 네모 테두리를 그립니다. R을 한 번 더 누르면 채운 사각형", 0,
              'R'};
    case ToolbarItem::ToolFilledRectangle:
      return {L"채운 사각형", L"속까지 칠한 네모를 그립니다. 투명도를 낮추면 아래가 비칩니다", 0,
              'R'};
    case ToolbarItem::ToolEllipse:
      return {L"타원", L"끌어서 원이나 타원을 그립니다. E를 한 번 더 누르면 채운 타원", 0, 'E'};
    case ToolbarItem::ToolFilledEllipse:
      return {L"채운 타원", L"속까지 칠한 원을 그립니다", 0, 'E'};
    case ToolbarItem::ToolLine:
      return {L"직선", L"두 점을 잇는 선을 그립니다", 0, 'L'};
    case ToolbarItem::ToolArrow:
      return {L"화살표", L"끝에 화살촉이 붙은 선을 그립니다", 0, 'A'};
    case ToolbarItem::ToolPen:
      return {L"펜", L"마우스를 따라 자유롭게 그립니다", 0, 'P'};
    case ToolbarItem::ToolHighlighter:
      return {L"형광펜", L"반투명하게 덧칠해 강조합니다", 0, 'H'};
    case ToolbarItem::ToolText:
      return {L"텍스트", L"클릭한 자리에 글자를 넣습니다. Enter로 끝냅니다", 0, 'T'};
    case ToolbarItem::ToolNumber:
      return {L"번호", L"클릭한 자리에 번호를 찍습니다. 찍을 때마다 하나씩 올라갑니다", 0, 'N'};
    case ToolbarItem::NumberValue:
      return {std::format(L"다음 번호 — {}", next_number),
              L"눌러서 1~99 중에 고릅니다. 이미 찍은 번호는 두 번 눌러 바꿉니다"};
    case ToolbarItem::Smoothing:
      return {std::format(L"자유선 다듬기 — {} ({})", index, SmoothingWord(index)),
              L"0이면 마우스가 지나간 그대로, 높일수록 손떨림을 펴서 직선에 가깝게 "
              L"그립니다. 고른 자유선이 있으면 그 선에도 바로 적용됩니다"};
    case ToolbarItem::ToolMosaic:
      return {L"모자이크", L"끌어서 덮은 자리를 네모지게 뭉갭니다", 0, 'M'};
    case ToolbarItem::ToolBlur:
      return {L"블러", L"끌어서 덮은 자리를 흐리게 만듭니다", 0, 'B'};
    case ToolbarItem::ToolCrop:
      return {L"자르기", L"남길 영역만 끌어서 고르면 그대로 잘립니다", 0, 'C'};
    case ToolbarItem::RotateLeft:
      return {L"왼쪽으로 회전", L"이미지를 반시계 방향으로 90도 돌립니다"};
    case ToolbarItem::RotateRight:
      return {L"오른쪽으로 회전", L"이미지를 시계 방향으로 90도 돌립니다"};
    case ToolbarItem::Undo:
      return {L"되돌리기", L"마지막 편집을 취소합니다", kModControl, 'Z'};
    case ToolbarItem::Redo:
      return {L"다시 실행", L"되돌린 편집을 다시 적용합니다", kModControl, 'Y'};
    case ToolbarItem::Copy:
      return {L"복사", L"주석까지 합친 그림을 클립보드에 넣습니다", kModControl, 'C'};
    case ToolbarItem::Save:
      return {L"저장", L"설정한 폴더에 이름을 자동으로 지어 저장합니다", kModControl, 'S'};
    case ToolbarItem::SaveAs:
      return {L"다른 이름으로 저장", L"폴더와 파일 이름, 형식을 직접 고릅니다",
              kModControl | kModShift, 'S'};
    case ToolbarItem::Close:
      return {L"닫기", L"편집 창을 닫습니다", 0, VK_ESCAPE};
    case ToolbarItem::PaletteOpen:
      return {L"색 고르기", L"스포이드로 화면에서 색을 뽑을 수 있습니다", 0, 0};

    case ToolbarItem::ThicknessDot:
      return {std::format(L"선 굵기 — {}px", index),
              L"눌러서 자주 쓰는 값으로 넘깁니다. [ 와 ]는 1px씩(Shift와 함께면 5px씩)"};

    case ToolbarItem::ThicknessSlider:
      return {std::format(L"선 굵기 — {}px", index),
              L"1에서 48까지 연속으로 정합니다. 글자 크기와 모자이크 블록도 따라갑니다"};

    case ToolbarItem::AlphaSlider:
      return {std::format(L"투명도 — {}%", index),
              L"0%면 보이지 않습니다. 아래가 비쳐야 할 때 낮춥니다"};

    case ToolbarItem::Swatch:
      return {kPaletteNames[index],
              L"앞으로 그릴 주석의 색입니다. 오른쪽 클릭으로 이 칸의 색을 바꿉니다",
              0, static_cast<uint32_t>('1' + index)};
    case ToolbarItem::Thickness:
      return {std::format(L"굵기 {}  ([ 와 ])", index + 1),
              L"앞으로 그릴 선과 글자의 굵기입니다"};
    default:
      break;
  }
  return {};
}

// 대화상자에 미리 넣어 둘 파일 이름. 설정의 템플릿은 앱이 쓰는 것이고,
// 여기서는 사용자가 어차피 고쳐 쓸 자리이므로 시각만 박아 둔다.
std::wstring DefaultSaveName() {
  SYSTEMTIME now{};
  GetLocalTime(&now);
  return std::format(L"quriCapture_{:04}{:02}{:02}_{:02}{:02}{:02}", now.wYear, now.wMonth,
                     now.wDay, now.wHour, now.wMinute, now.wSecond);
}

// "다른 이름으로 저장" 대화상자. 고른 경로를 out에 넣고 true를 돌려준다.
// 취소는 실패가 아니므로 로그를 남기지 않는다.
bool AskSavePath(HWND owner, const Settings& settings, std::wstring& out) {
  ComPtr<IFileSaveDialog> dialog;
  const HRESULT hr = CoCreateInstance(CLSID_FileSaveDialog, nullptr, CLSCTX_INPROC_SERVER,
                                      IID_PPV_ARGS(dialog.GetAddressOf()));
  if (FAILED(hr)) {
    QC_ERROR(L"저장 대화상자를 열지 못했습니다 (0x{:08X})", static_cast<uint32_t>(hr));
    return false;
  }

  const COMDLG_FILTERSPEC filters[] = {
      {L"PNG 이미지 (*.png)", L"*.png"},
      {L"JPEG 이미지 (*.jpg)", L"*.jpg;*.jpeg"},
      {L"비트맵 (*.bmp)", L"*.bmp"},
  };
  dialog->SetFileTypes(static_cast<UINT>(std::size(filters)), filters);

  // 처음 고를 형식은 설정과 맞춘다. 대화상자의 인덱스는 1부터다.
  UINT type_index = 1;
  const wchar_t* extension = L"png";
  if (settings.format == ImageFormat::Jpeg) {
    type_index = 2;
    extension = L"jpg";
  } else if (settings.format == ImageFormat::Bmp) {
    type_index = 3;
    extension = L"bmp";
  }
  dialog->SetFileTypeIndex(type_index);
  dialog->SetDefaultExtension(extension);
  dialog->SetTitle(L"다른 이름으로 저장");
  dialog->SetFileName(DefaultSaveName().c_str());

  if (!settings.save_directory.empty()) {
    ComPtr<IShellItem> folder;
    if (SUCCEEDED(SHCreateItemFromParsingName(settings.save_directory.c_str(), nullptr,
                                              IID_PPV_ARGS(folder.GetAddressOf())))) {
      dialog->SetFolder(folder.Get());
    }
  }

  DWORD options = 0;
  dialog->GetOptions(&options);
  dialog->SetOptions(options | FOS_OVERWRITEPROMPT | FOS_FORCEFILESYSTEM | FOS_PATHMUSTEXIST);

  if (FAILED(dialog->Show(owner))) {
    return false;  // 사용자가 취소했다
  }

  ComPtr<IShellItem> chosen;
  if (FAILED(dialog->GetResult(chosen.GetAddressOf()))) {
    return false;
  }
  wchar_t* raw = nullptr;
  if (FAILED(chosen->GetDisplayName(SIGDN_FILESYSPATH, &raw)) || raw == nullptr) {
    return false;
  }
  out.assign(raw);
  CoTaskMemFree(raw);
  return true;
}

// 상태줄에는 전체 경로 대신 파일 이름만 보여 준다. 경로는 금방 잘려 버린다.
std::wstring FileNameOf(const std::wstring& path) {
  const size_t slash = path.find_last_of(L"\\/");
  return slash == std::wstring::npos ? path : path.substr(slash + 1);
}

}  // namespace

EditorWindow::~EditorWindow() { Shutdown(); }

void EditorWindow::Attach(D3DContext& d3d, HINSTANCE instance, DeliverFn deliver, PrefsFn prefs,
                          IdleFn idle) {
  d3d_ = &d3d;
  instance_ = instance;
  deliver_ = std::move(deliver);
  prefs_ = std::move(prefs);
  idle_ = std::move(idle);
}

void EditorWindow::NotifyEmpty() {
  if (idle_) {
    idle_();
  }
}

void EditorWindow::Shutdown() {
  tabs_.clear();
  active_tab_ = -1;
  canvas_.ReleaseResources();
  renderer_.Shutdown();
  if (hwnd_ != nullptr) {
    DestroyWindow(hwnd_);  // WM_DESTROY에서 hwnd_를 비운다
  }
}

bool EditorWindow::IsOpen() const {
  return hwnd_ != nullptr && IsWindowVisible(hwnd_) != FALSE;
}

void EditorWindow::ReleaseRenderer() {
  if (IsOpen()) {
    return;  // 열려 있는 동안은 건드리지 않는다
  }
  canvas_.ReleaseResources();
  renderer_.Shutdown();
}

float EditorWindow::Scale() const {
  if (hwnd_ == nullptr) {
    return 1.0f;
  }
  const UINT dpi = GetDpiForWindow(hwnd_);
  return dpi > 0 ? static_cast<float>(dpi) / 96.0f : 1.0f;
}

// ---------------------------------------------------------------------------
// 창
// ---------------------------------------------------------------------------

bool EditorWindow::EnsureWindow() {
  if (hwnd_ != nullptr) {
    return true;
  }
  static bool registered = false;
  if (!registered) {
    WNDCLASSEXW wc{};
    wc.cbSize = sizeof(wc);
    // 번호 스티커를 두 번 눌러 숫자를 바꾸므로 더블클릭 메시지가 필요하다.
    wc.style = CS_DBLCLKS;
    wc.lpfnWndProc = &EditorWindow::StaticWndProc;
    wc.hInstance = instance_;
    wc.hCursor = LoadCursorW(nullptr, IDC_ARROW);
    wc.hbrBackground = nullptr;
    wc.lpszClassName = kWindowClass;
    // 리소스 ID 1은 매니페스트(RT_MANIFEST)다. 아이콘은 IDI_QURICAPTURE(101).
    wc.hIcon = AppIconLarge(instance_);
    wc.hIconSm = AppIconSmall(instance_);
    if (RegisterClassExW(&wc) == 0) {
      QC_ERROR(L"에디터 창 클래스 등록 실패 (오류 {})", GetLastError());
      return false;
    }
    registered = true;
  }

  hwnd_ = CreateWindowExW(0, kWindowClass, L"quriCapture 편집", WS_OVERLAPPEDWINDOW,
                          CW_USEDEFAULT, CW_USEDEFAULT, 1100, 760, nullptr, nullptr, instance_,
                          this);
  if (hwnd_ == nullptr) {
    QC_ERROR(L"에디터 창 생성 실패 (오류 {})", GetLastError());
    return false;
  }
  return true;
}

bool EditorWindow::EnsureRenderer() {
  if (hwnd_ == nullptr || d3d_ == nullptr) {
    return false;
  }
  RECT client{};
  GetClientRect(hwnd_, &client);
  const uint32_t width = static_cast<uint32_t>((std::max)(1L, client.right - client.left));
  const uint32_t height = static_cast<uint32_t>((std::max)(1L, client.bottom - client.top));

  if (renderer_.IsReady()) {
    return renderer_.Resize(width, height);
  }
  // 성능예산 6.3-⑤: 에디터 자원은 실제로 편집할 때 처음 만든다.
  if (!renderer_.Initialize(*d3d_, hwnd_, width, height, L"에디터 렌더러")) {
    return false;
  }
  canvas_.Attach(&renderer_, &Doc());
  return true;
}

namespace {

// SetForegroundWindow는 부르는 쪽이 포그라운드를 쥐고 있지 않으면 아무 말 없이
// 실패한다. 오버레이가 닫히는 순간 포그라운드는 캡처 직전에 쓰던 다른 앱으로
// 돌아가므로, 그 상태에서 편집 창을 열면 다른 창 뒤에 숨은 채로 뜬다.
// 그래서 세 가지를 겹쳐 쓴다. 잠깐 최상위로 올려 Z-순서를 강제하고,
// 실패하면 포그라운드 스레드에 입력을 붙여 한 번 더 시도한다.
// (오버레이가 쓰는 것과 같은 수법이다.)
void ForceToFront(HWND hwnd) {
  if (IsIconic(hwnd)) {
    ShowWindow(hwnd, SW_RESTORE);
  }

  // 계속 최상위로 두면 다른 작업을 가려 성가시다. 올린 직후 바로 풀어 준다.
  SetWindowPos(hwnd, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW);
  SetWindowPos(hwnd, HWND_NOTOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW);

  if (!SetForegroundWindow(hwnd)) {
    const DWORD foreground_thread =
        GetWindowThreadProcessId(GetForegroundWindow(), nullptr);
    const DWORD this_thread = GetCurrentThreadId();
    if (foreground_thread != 0 && foreground_thread != this_thread &&
        AttachThreadInput(this_thread, foreground_thread, TRUE)) {
      SetForegroundWindow(hwnd);
      BringWindowToTop(hwnd);
      AttachThreadInput(this_thread, foreground_thread, FALSE);
    }
  }

  SetActiveWindow(hwnd);
  SetFocus(hwnd);
}

}  // namespace

Document& EditorWindow::Doc() {
  if (active_tab_ >= 0 && static_cast<size_t>(active_tab_) < tabs_.size()) {
    return tabs_[static_cast<size_t>(active_tab_)]->document;
  }
  return empty_document_;
}

const Document& EditorWindow::Doc() const {
  if (active_tab_ >= 0 && static_cast<size_t>(active_tab_) < tabs_.size()) {
    return tabs_[static_cast<size_t>(active_tab_)]->document;
  }
  return empty_document_;
}

size_t EditorWindow::ImageBytes() const {
  size_t total = 0;
  for (const auto& tab : tabs_) {
    total += tab->document.Image().pixels.size();
  }
  return total;
}

void EditorWindow::ActivateTab(int index) {
  if (index < 0 || static_cast<size_t>(index) >= tabs_.size() || index == active_tab_) {
    return;
  }

  // 떠나기 전에 지금 보던 상태를 그 탭에 넣어 둔다.
  if (active_tab_ >= 0 && static_cast<size_t>(active_tab_) < tabs_.size()) {
    if (text_index_ >= 0) {
      CommitText();  // 글자를 쓰다 말고 탭을 옮기면 쓰던 것이 사라진다
    }
    Tab& leaving = *tabs_[static_cast<size_t>(active_tab_)];
    leaving.view = canvas_.View();
    leaving.selected = selected_;
    leaving.text_index = -1;  // 위에서 확정했으므로 들고 갈 것이 없다
  }

  active_tab_ = index;
  Tab& entering = *tabs_[static_cast<size_t>(index)];

  // 그리다 만 것은 탭을 따라가지 않는다.
  has_preview_ = false;
  dragging_ = false;
  crop_dragging_ = false;
  moving_ = -1;
  resizing_ = -1;
  selected_ = entering.selected;
  text_index_ = entering.text_index;
  next_number_ = entering.document.NextNumber();
  status_.clear();

  canvas_.Attach(&renderer_, &entering.document);
  if (!canvas_.RebuildBackground()) {
    QC_ERROR(L"탭을 바꾸면서 배경 비트맵을 만들지 못했습니다");
  }
  LayoutToolbar();  // 뷰포트를 다시 잡아 준다
  if (entering.view.scale > 0.0f) {
    canvas_.SetView(entering.view);
  } else {
    canvas_.FitToViewport();
  }
  Render();
}

bool EditorWindow::CloseTab(int index) {
  if (index < 0 || static_cast<size_t>(index) >= tabs_.size()) {
    return false;
  }
  if (index == active_tab_ && text_index_ >= 0) {
    CommitText();
  }
  if (tabs_[static_cast<size_t>(index)]->document.Dirty() && !ConfirmDiscard()) {
    return false;
  }

  const bool closing_active = index == active_tab_;
  tabs_.erase(tabs_.begin() + index);

  if (tabs_.empty()) {
    active_tab_ = -1;
    selected_ = -1;
    text_index_ = -1;
    has_preview_ = false;
    canvas_.Attach(&renderer_, &empty_document_);
    canvas_.ReleaseResources();
    tab_rects_.clear();
    tab_close_rects_.clear();
    hover_tab_ = -1;
    ShowWindow(hwnd_, SW_HIDE);
    NotifyEmpty();
    return true;
  }

  if (!closing_active) {
    // 보고 있던 탭은 그대로 둔다. 앞쪽이 하나 빠졌으면 번호만 당겨진다.
    // (unique_ptr로 담았으므로 문서의 주소는 그대로다 — Canvas를 다시 걸 필요가 없다)
    if (index < active_tab_) {
      --active_tab_;
    }
    hover_tab_ = -1;
    return true;
  }

  // 보고 있던 탭을 닫았다. 지운 자리를 그대로 이어받고, 맨 끝이었으면 하나 앞으로.
  const int wanted = (std::min)(index, static_cast<int>(tabs_.size()) - 1);
  // ActivateTab은 "이미 그 탭"이면 아무것도 하지 않으므로 먼저 어긋나게 둔다.
  active_tab_ = -1;
  selected_ = -1;
  text_index_ = -1;
  hover_tab_ = -1;
  ActivateTab(wanted);
  return true;
}

bool EditorWindow::Open(CpuImage& image, const Settings& settings) {
  if (!image.IsValid()) {
    return false;
  }

  settings_ = settings;
  // 설정의 값은 "시작값"이다. 한 번 가져온 뒤로는 에디터가 들고 있는 것이
  // 맞다 — 캡처할 때마다 설정 파일의 값으로 되돌리면 방금 슬라이더로 맞춰
  // 놓은 손맛이 다음 캡처에서 매번 날아간다.
  if (!smoothing_loaded_) {
    smoothing_ = (std::max)(0, (std::min)(100, settings_.stroke_smoothing));
    smoothing_loaded_ = true;
  }
  LoadStyleFromSettings();
  if (!EnsureWindow()) {
    return false;
  }

  // 탭이 쌓이는 만큼 이미지도 통째로 메모리에 남는다. 4K 한 장이 33MB쯤이라
  // 무한정 열어 둘 수는 없다(성능예산 6.2). 꽉 차면 편집하지 않은 가장 오래된
  // 탭부터 밀어낸다 — 손대지 않은 것은 히스토리에 그대로 남아 있다.
  if (tabs_.size() >= kMaxTabs) {
    int victim = -1;
    for (size_t i = 0; i < tabs_.size(); ++i) {
      if (!tabs_[i]->document.Dirty()) {
        victim = static_cast<int>(i);
        break;
      }
    }
    if (victim < 0) {
      // 전부 편집 중이다. 말없이 버리면 안 되는 상황이라 물어본다.
      const int answer = MessageBoxW(
          hwnd_,
          L"편집 창에 저장하지 않은 탭이 가득 찼습니다.\n"
          L"가장 먼저 연 탭을 버리고 새 캡처를 열까요?\n\n"
          L"\"아니요\"를 고르면 새 캡처는 탭으로 열지 않습니다.\n"
          L"(설정대로 파일 저장과 최근 캡처 기록은 그대로 됩니다)",
          L"quriCapture 편집", MB_YESNO | MB_ICONWARNING);
      if (answer != IDYES) {
        return false;
      }
      victim = 0;
    }
    QC_INFO(L"탭이 가득 차 {}번 탭을 닫습니다", victim + 1);
    tabs_.erase(tabs_.begin() + victim);
    if (active_tab_ > victim) {
      --active_tab_;
    } else if (active_tab_ == victim) {
      active_tab_ = -1;
    }
  }

  const bool first_tab = tabs_.empty();

  // 첫 탭일 때만 창 크기를 그림에 맞춘다. 이미 열려 있는 창을 캡처할 때마다
  // 제멋대로 키웠다 줄였다 하면 쓰던 자리가 매번 흐트러진다.
  if (first_tab) {
    const Rect work = WorkAreaRectForCursor();
    const float scale = Scale();
    const int chrome_w = GetSystemMetrics(SM_CXFRAME) * 2;
    const int chrome_h = GetSystemMetrics(SM_CYFRAME) * 2 + GetSystemMetrics(SM_CYCAPTION);
    const int want_w = static_cast<int>(image.width) + chrome_w;
    const int want_h = static_cast<int>(image.height) +
                       static_cast<int>((kToolbarHeight + kStatusHeight) * scale) + chrome_h;

    const int max_w = (std::max)(1160, work.Width() - 80);
    const int max_h = (std::max)(620, work.Height() - 80);
    const int win_w = (std::min)((std::max)(want_w, 1160), max_w);
    const int win_h = (std::min)((std::max)(want_h, 620), max_h);
    const int x = work.left + (work.Width() - win_w) / 2;
    const int y = work.top + (work.Height() - win_h) / 2;
    SetWindowPos(hwnd_, nullptr, x, y, win_w, win_h, SWP_NOZORDER | SWP_NOACTIVATE);
  }

  auto tab = std::make_unique<Tab>();
  tab->title = std::format(L"캡처 {}", next_tab_number_++);
  tab->document.Reset(std::move(image));
  tabs_.push_back(std::move(tab));

  has_preview_ = false;
  crop_dragging_ = false;
  status_.clear();
  hover_button_ = -1;
  hover_tab_ = -1;
  tooltip_visible_ = false;

  if (!EnsureRenderer()) {
    return false;
  }

  // ActivateTab이 Canvas 연결·배경·뷰포트·배율을 한곳에서 처리한다.
  const int opened = static_cast<int>(tabs_.size()) - 1;
  const int previous = active_tab_;
  active_tab_ = -1;
  ActivateTab(opened);
  if (active_tab_ != opened) {
    // 활성화에 실패했으면 들어온 적 없는 셈 친다.
    active_tab_ = previous;
    tabs_.pop_back();
    return false;
  }

  ShowWindow(hwnd_, SW_SHOW);
  ForceToFront(hwnd_);
  InvalidateRect(hwnd_, nullptr, FALSE);

  QC_INFO(L"에디터 열림 — {}x{}, 탭 {}개 (전면 {})", Doc().Width(), Doc().Height(), tabs_.size(),
          GetForegroundWindow() == hwnd_);
  return true;
}

LRESULT CALLBACK EditorWindow::StaticWndProc(HWND hwnd, UINT message, WPARAM wparam,
                                             LPARAM lparam) {
  EditorWindow* self = nullptr;
  if (message == WM_NCCREATE) {
    auto* create = reinterpret_cast<CREATESTRUCTW*>(lparam);
    self = static_cast<EditorWindow*>(create->lpCreateParams);
    SetWindowLongPtrW(hwnd, GWLP_USERDATA, reinterpret_cast<LONG_PTR>(self));
    self->hwnd_ = hwnd;
  } else {
    self = reinterpret_cast<EditorWindow*>(GetWindowLongPtrW(hwnd, GWLP_USERDATA));
  }
  if (self != nullptr) {
    return self->HandleMessage(message, wparam, lparam);
  }
  return DefWindowProcW(hwnd, message, wparam, lparam);
}

LRESULT EditorWindow::HandleMessage(UINT message, WPARAM wparam, LPARAM lparam) {
  switch (message) {
    case WM_SIZE:
      if (wparam != SIZE_MINIMIZED && renderer_.IsReady()) {
        EnsureRenderer();
        LayoutToolbar();
        Render();
      }
      return 0;

    case WM_PAINT: {
      PAINTSTRUCT ps{};
      BeginPaint(hwnd_, &ps);
      Render();
      EndPaint(hwnd_, &ps);
      return 0;
    }

    case WM_ERASEBKGND:
      return 1;  // D2D가 전부 그린다

    case WM_GETMINMAXINFO: {
      auto* info = reinterpret_cast<MINMAXINFO*>(lparam);
      // 툴바가 한 줄에 다 들어가야 하는 최소 폭이다. 버튼을 더 붙이면 같이 늘려야 한다.
      // (채운 사각형·채운 타원이 늘면서 33px씩 두 칸이 더 필요해졌다)
      info->ptMinTrackSize.x = 1226;
      info->ptMinTrackSize.y = 620;
      return 0;
    }

    case WM_DPICHANGED: {
      auto* suggested = reinterpret_cast<RECT*>(lparam);
      SetWindowPos(hwnd_, nullptr, suggested->left, suggested->top,
                   suggested->right - suggested->left, suggested->bottom - suggested->top,
                   SWP_NOZORDER | SWP_NOACTIVATE);
      LayoutToolbar();
      Render();
      return 0;
    }

    case WM_LBUTTONDOWN:
      // 누른 사람에게 설명은 더 필요 없다.
      HideTooltip();
      SetCapture(hwnd_);
      OnMouseDown(D2D1::Point2F(static_cast<float>(GET_X_LPARAM(lparam)),
                                static_cast<float>(GET_Y_LPARAM(lparam))),
                  false);
      return 0;

    case WM_LBUTTONDBLCLK: {
      HideTooltip();
      const D2D1_POINT_2F p = D2D1::Point2F(static_cast<float>(GET_X_LPARAM(lparam)),
                                            static_cast<float>(GET_Y_LPARAM(lparam)));
      // 이미 찍어 둔 번호를 두 번 누르면 그 자리에서 숫자를 바꾼다. 지우고 다시
      // 찍으면 뒤 번호가 전부 밀리므로, 고치는 길이 따로 있어야 한다.
      if (PointInRect(canvas_.Viewport(), p)) {
        const D2D1_POINT_2F doc = canvas_.ViewToDoc(p);
        const int hit = Doc().HitTest(doc, 4.0f * canvas_.ViewToDocScale());
        if (hit >= 0 && Doc().Shapes()[static_cast<size_t>(hit)].kind == ShapeKind::Number) {
          selected_ = hit;
          Render();
          ShowNumberMenu(hit);
          return 0;
        }
      }
      SetCapture(hwnd_);
      OnMouseDown(p, false);
      return 0;
    }

    case WM_TIMER:
      if (wparam == kTooltipTimerId) {
        KillTimer(hwnd_, kTooltipTimerId);
        if (hover_button_ >= 0 && !tooltip_visible_) {
          tooltip_visible_ = true;
          Render();
        }
      }
      return 0;

    case WM_MOUSELEAVE:
      // 커서가 창 밖으로 나갔다. WM_MOUSEMOVE만으로는 이걸 알 수 없어서
      // OnMouseMove에서 TrackMouseEvent로 미리 신청해 둔다.
      tracking_leave_ = false;
      if (hover_button_ >= 0 || hover_tab_ >= 0 || tooltip_visible_) {
        hover_button_ = -1;
        hover_tab_ = -1;
        hover_tab_close_ = false;
        HideTooltip();
        Render();
      }
      return 0;

    case WM_RBUTTONDOWN:
      OnMouseDown(D2D1::Point2F(static_cast<float>(GET_X_LPARAM(lparam)),
                                static_cast<float>(GET_Y_LPARAM(lparam))),
                  true);
      return 0;

    case WM_MBUTTONDOWN:
      SetCapture(hwnd_);
      panning_ = true;
      last_view_ = D2D1::Point2F(static_cast<float>(GET_X_LPARAM(lparam)),
                                 static_cast<float>(GET_Y_LPARAM(lparam)));
      return 0;

    case WM_MBUTTONUP:
      panning_ = false;
      ReleaseCapture();
      return 0;

    case WM_MOUSEMOVE:
      OnMouseMove(D2D1::Point2F(static_cast<float>(GET_X_LPARAM(lparam)),
                                static_cast<float>(GET_Y_LPARAM(lparam))));
      return 0;

    case WM_LBUTTONUP:
      ReleaseCapture();
      OnMouseUp(D2D1::Point2F(static_cast<float>(GET_X_LPARAM(lparam)),
                              static_cast<float>(GET_Y_LPARAM(lparam))));
      return 0;

    case WM_MOUSEWHEEL: {
      POINT pt{GET_X_LPARAM(lparam), GET_Y_LPARAM(lparam)};
      ScreenToClient(hwnd_, &pt);
      const int delta = GET_WHEEL_DELTA_WPARAM(wparam);
      const float factor = delta > 0 ? 1.15f : 1.0f / 1.15f;
      canvas_.SetZoom(canvas_.Zoom() * factor,
                      D2D1::Point2F(static_cast<float>(pt.x), static_cast<float>(pt.y)));
      Render();
      return 0;
    }

    case WM_KEYDOWN:
      OnKey(wparam);
      return 0;

    case WM_CHAR:
      OnChar(static_cast<wchar_t>(wparam));
      return 0;

    case WM_SETCURSOR:
      if (LOWORD(lparam) == HTCLIENT) {
        POINT pt{};
        GetCursorPos(&pt);
        ScreenToClient(hwnd_, &pt);
        const D2D1_POINT_2F p =
            D2D1::Point2F(static_cast<float>(pt.x), static_cast<float>(pt.y));
        const int handle = tool_ == Tool::Select ? canvas_.HandleAt(p, selected_) : -1;
        if (handle >= 0) {
          // 선·화살표는 끝점을 아무 방향으로나 끌 수 있으니 방향 화살표가 거짓말이 된다.
          const int count =
              Doc().Shapes()[static_cast<size_t>(selected_)].HandleCount();
          const wchar_t* shape_cursor = IDC_SIZEALL;
          if (count == 4) {
            shape_cursor = (handle == 0 || handle == 3) ? IDC_SIZENWSE : IDC_SIZENESW;
          }
          SetCursor(LoadCursorW(nullptr, shape_cursor));
        } else if (PointInRect(canvas_.Viewport(), p) && tool_ != Tool::Select) {
          SetCursor(LoadCursorW(nullptr, IDC_CROSS));
        } else {
          SetCursor(LoadCursorW(nullptr, IDC_ARROW));
        }
        return TRUE;
      }
      break;

    case WM_CLOSE:
      RequestClose();
      return 0;

    case WM_DESTROY:
      hwnd_ = nullptr;
      return 0;

    default:
      break;
  }
  return DefWindowProcW(hwnd_, message, wparam, lparam);
}

// ---------------------------------------------------------------------------
// 툴바 배치
// ---------------------------------------------------------------------------

void EditorWindow::LayoutToolbar() {
  buttons_.clear();
  if (hwnd_ == nullptr) {
    return;
  }
  LayoutTabs();

  RECT client{};
  GetClientRect(hwnd_, &client);
  const float scale = Scale();
  // 툴바는 탭 줄 아래에서 시작한다. 탭이 하나뿐이면 줄이 없으므로 0이다.
  const float strip = TabStripHeight();
  const float bar_h = kToolbarHeight * scale;
  const float status_h = kStatusHeight * scale;
  const float btn = kButtonSize * scale;
  const float gap = kButtonGap * scale;
  const float swatch = kSwatchSize * scale;
  const float sep = kSeparatorWidth * scale;
  const float pad = kEdgePad * scale;

  float x = pad;
  const float y = strip + (bar_h - btn) * 0.5f;

  auto add = [&](ToolbarItem item, float size, int index = 0) {
    Button b;
    b.item = item;
    b.index = index;
    const float top = strip + (bar_h - size) * 0.5f;
    b.rect = Rect{static_cast<int32_t>(x), static_cast<int32_t>(top),
                  static_cast<int32_t>(x + size), static_cast<int32_t>(top + size)};
    buttons_.push_back(b);
    x += size + gap;
  };

  const ToolbarItem tools[] = {
      ToolbarItem::ToolSelect,
      // 테두리와 채우기를 나란히 둔다. 떨어뜨려 놓으면 둘이 같은 도형의
      // 두 모습이라는 것이 안 보인다.
      ToolbarItem::ToolRectangle,   ToolbarItem::ToolFilledRectangle,
      ToolbarItem::ToolEllipse,     ToolbarItem::ToolFilledEllipse,
      ToolbarItem::ToolLine,   ToolbarItem::ToolArrow,       ToolbarItem::ToolPen,
      ToolbarItem::ToolHighlighter, ToolbarItem::ToolText,   ToolbarItem::ToolNumber,
      // 번호 고르개는 번호 도구 바로 옆에 둔다. 떨어뜨려 놓으면 둘이 한 쌍인 줄 모른다.
      ToolbarItem::NumberValue,
      ToolbarItem::ToolMosaic, ToolbarItem::ToolBlur,        ToolbarItem::ToolCrop,
  };
  for (ToolbarItem item : tools) {
    add(item, btn);
  }

  x += sep;
  add(ToolbarItem::RotateLeft, btn);
  add(ToolbarItem::RotateRight, btn);
  add(ToolbarItem::Undo, btn);
  add(ToolbarItem::Redo, btn);

  x += sep;
  for (int i = 0; i < kPaletteSlots; ++i) {
    add(ToolbarItem::Swatch, swatch, i);
  }
  // 견본 끝에 선택기 단추. 여덟 칸에 없는 색을 쓸 때 여기로 연다.
  add(ToolbarItem::PaletteOpen, swatch, 0);

  // 굵기: 지금 값을 보여 주는 점 + 1~48 슬라이더.
  x += sep;
  add(ToolbarItem::ThicknessDot, btn, 0);

  // 오른쪽 묶음이 시작되는 자리. 슬라이더들은 그 앞까지만 쓸 수 있다.
  const float right_group = static_cast<float>(client.right) - pad - 4.0f * (btn + gap);

  // 슬라이더 셋 — 굵기 · 투명도 · 자유선 다듬기.
  //
  // 자리가 모자라면 **뒤쪽부터 접는다.** 버튼을 밀어내는 것보다 낫고,
  // 세 개 중 다듬기가 제일 덜 쓰인다.
  auto add_slider = [&](ToolbarItem item, float want, float value_w) {
    const float avail = right_group - (x + sep) - value_w * scale - gap;
    const float track = (std::min)(want * scale, avail);
    if (track < kSliderTrackMin * scale) {
      return;
    }
    x += sep;
    Button b;
    b.item = item;
    // rect는 홈만 덮는다. 숫자는 오른쪽에 덧그릴 뿐이라 집히면 안 된다 —
    // 숫자 위에서 끌기 시작하면 값이 끝으로 튄다.
    const float top = strip + (bar_h - btn) * 0.5f;
    b.rect = Rect{static_cast<int32_t>(x), static_cast<int32_t>(top),
                  static_cast<int32_t>(x + track), static_cast<int32_t>(top + btn)};
    buttons_.push_back(b);
    x += track + value_w * scale + gap;
  };
  add_slider(ToolbarItem::ThicknessSlider, kThicknessTrackMax, kSliderValueW);
  add_slider(ToolbarItem::AlphaSlider, kAlphaTrackMax, kAlphaValueW);
  add_slider(ToolbarItem::Smoothing, kSliderTrackMax, kSliderValueW);

  // 오른쪽 묶음은 끝에서부터 역순으로 붙인다.
  float rx = static_cast<float>(client.right) - pad - btn;
  auto add_right = [&](ToolbarItem item) {
    Button b;
    b.item = item;
    b.rect = Rect{static_cast<int32_t>(rx), static_cast<int32_t>(y),
                  static_cast<int32_t>(rx + btn), static_cast<int32_t>(y + btn)};
    buttons_.push_back(b);
    rx -= btn + gap;
  };
  add_right(ToolbarItem::Close);
  add_right(ToolbarItem::SaveAs);
  add_right(ToolbarItem::Save);
  add_right(ToolbarItem::Copy);

  canvas_.SetViewport(Rect{0, static_cast<int32_t>(strip + bar_h), client.right,
                           static_cast<int32_t>(static_cast<float>(client.bottom) - status_h)});
}

// ---------------------------------------------------------------------------
// 탭 줄
// ---------------------------------------------------------------------------

float EditorWindow::TabStripHeight() const {
  return TabStripVisible() ? kTabHeight * Scale() : 0.0f;
}

void EditorWindow::LayoutTabs() {
  tab_rects_.clear();
  tab_close_rects_.clear();
  if (!TabStripVisible() || hwnd_ == nullptr) {
    return;
  }

  RECT client{};
  GetClientRect(hwnd_, &client);
  const float scale = Scale();
  const float height = kTabHeight * scale;
  const float pad = kEdgePad * scale;
  const float available = static_cast<float>(client.right) - pad * 2.0f;

  // 탭이 늘어나면 폭을 줄여 끼워 넣는다. 다 못 들어가면 더 줄이지 않고 잘라
  // 버린다 — 글자가 한 자도 안 보이는 탭은 있으나 마나다.
  const float count = static_cast<float>(tabs_.size());
  float width = (std::min)(kTabMaxWidth * scale, available / count);
  width = (std::max)(width, kTabMinWidth * scale);

  float x = pad;
  for (size_t i = 0; i < tabs_.size(); ++i) {
    if (x + width > static_cast<float>(client.right)) {
      break;  // 더는 자리가 없다
    }
    const Rect rect{static_cast<int32_t>(x), 0, static_cast<int32_t>(x + width),
                    static_cast<int32_t>(height)};
    tab_rects_.push_back(rect);

    const float close_size = 14.0f * scale;
    const float cx = x + width - close_size - 6.0f * scale;
    const float cy = (height - close_size) * 0.5f;
    tab_close_rects_.push_back(Rect{static_cast<int32_t>(cx), static_cast<int32_t>(cy),
                                    static_cast<int32_t>(cx + close_size),
                                    static_cast<int32_t>(cy + close_size)});
    x += width + 2.0f * scale;
  }
}

int EditorWindow::TabAt(D2D1_POINT_2F view, bool* close_hit) const {
  if (close_hit != nullptr) {
    *close_hit = false;
  }
  for (size_t i = 0; i < tab_rects_.size(); ++i) {
    if (!PointInRect(tab_rects_[i], view)) {
      continue;
    }
    if (close_hit != nullptr && i < tab_close_rects_.size() &&
        PointInRect(tab_close_rects_[i], view)) {
      *close_hit = true;
    }
    return static_cast<int>(i);
  }
  return -1;
}

void EditorWindow::DrawTabs() {
  if (!TabStripVisible()) {
    return;
  }
  ID2D1DeviceContext* ctx = renderer_.Context();
  ctx->SetTransform(D2D1::Matrix3x2F::Identity());

  RECT client{};
  GetClientRect(hwnd_, &client);
  const float scale = Scale();
  const float height = kTabHeight * scale;

  ctx->FillRectangle(D2D1::RectF(0, 0, static_cast<float>(client.right), height),
                     renderer_.Brush(kTabStripBack));

  IDWriteTextFormat* format = renderer_.TextFormat(11.0f * scale, false);
  if (format == nullptr) {
    return;
  }
  format->SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);

  for (size_t i = 0; i < tab_rects_.size(); ++i) {
    const bool active = static_cast<int>(i) == active_tab_;
    const bool hovered = static_cast<int>(i) == hover_tab_;
    const D2D1_RECT_F box = ToD2D(tab_rects_[i]);

    // 활성 탭만 툴바와 같은 색으로 칠해 아래 내용과 이어 보이게 한다.
    if (active || hovered) {
      const D2D1_ROUNDED_RECT rr = D2D1::RoundedRect(
          D2D1::RectF(box.left, box.top + 3.0f * scale, box.right, box.bottom + 6.0f * scale),
          5.0f * scale, 5.0f * scale);
      ctx->FillRoundedRectangle(rr, renderer_.Brush(active ? kToolbarBack : kHover));
    }

    const Tab& tab = *tabs_[i];
    // 편집한 탭은 제목 앞에 점을 찍는다. 저장 안 한 것을 닫기 전에 알아보라고.
    std::wstring text = tab.document.Dirty() ? (L"• " + tab.title) : tab.title;
    const D2D1_RECT_F text_box =
        D2D1::RectF(box.left + 10.0f * scale, box.top,
                    static_cast<float>(tab_close_rects_[i].left) - 4.0f * scale, box.bottom);
    ctx->DrawTextW(text.c_str(), static_cast<UINT32>(text.size()), format, text_box,
                   renderer_.Brush(active ? kIconColor : kIconDim),
                   D2D1_DRAW_TEXT_OPTIONS_CLIP);

    // 닫기 ×
    const D2D1_RECT_F close = ToD2D(tab_close_rects_[i]);
    const bool close_hot = hovered && hover_tab_close_;
    if (close_hot) {
      ctx->FillRoundedRectangle(D2D1::RoundedRect(close, 3.0f * scale, 3.0f * scale),
                                renderer_.Brush(kHover));
    }
    const float inset = 4.0f * scale;
    ID2D1SolidColorBrush* mark =
        renderer_.Brush(close_hot ? kIconColor : (active ? kIconColor : kIconDim));
    ctx->DrawLine(D2D1::Point2F(close.left + inset, close.top + inset),
                  D2D1::Point2F(close.right - inset, close.bottom - inset), mark, 1.3f);
    ctx->DrawLine(D2D1::Point2F(close.right - inset, close.top + inset),
                  D2D1::Point2F(close.left + inset, close.bottom - inset), mark, 1.3f);
  }

  format->SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_NEAR);
}

int EditorWindow::ButtonAt(D2D1_POINT_2F view) const {
  for (size_t i = 0; i < buttons_.size(); ++i) {
    if (PointInRect(buttons_[i].rect, view)) {
      return static_cast<int>(i);
    }
  }
  return -1;
}

// ---------------------------------------------------------------------------
// 입력
// ---------------------------------------------------------------------------

Shape EditorWindow::MakeShape(D2D1_POINT_2F start) const {
  Shape shape;
  shape.kind = KindForTool(tool_);
  shape.color = color_;
  shape.filled = IsFilledTool(tool_);
  shape.thickness = thickness_;
  shape.p0 = start;
  shape.p1 = start;
  // 글자와 모자이크 블록도 굵기를 따라간다. 굵게 그리는 사람은 글자도
  // 크게 쓰고 블록도 굵게 쓰려는 것이 보통이다.
  shape.font_size = 14.0f + thickness_ * 1.6f;
  shape.block = (std::max)(2, static_cast<int>(6.0f + thickness_ * 1.2f));
  if (IsStrokeKind(shape.kind)) {
    shape.points.push_back(start);
    shape.smoothing = static_cast<float>(smoothing_) / 100.0f;
  }
  if (shape.kind == ShapeKind::Number) {
    shape.number = next_number_;
  }
  if (shape.kind == ShapeKind::Text) {
    shape.filled = true;  // 기본으로 배경 박스를 깐다
  }
  return shape;
}

void EditorWindow::OnMouseDown(D2D1_POINT_2F view, bool right) {
  // 탭 줄이 맨 위에 있으므로 툴바보다 먼저 본다.
  if (TabStripVisible()) {
    bool close_hit = false;
    const int tab = TabAt(view, &close_hit);
    if (tab >= 0) {
      if (!right) {
        if (close_hit) {
          ReleaseCapture();  // 확인 창이 뜰 수 있다
          CloseTab(tab);
          LayoutToolbar();
          Render();
        } else {
          ActivateTab(tab);
        }
      }
      return;
    }
    if (view.y < TabStripHeight()) {
      return;  // 탭 줄의 빈 자리
    }
  }

  const int button = ButtonAt(view);
  if (button >= 0) {
    const Button& b = buttons_[static_cast<size_t>(button)];
    if (right) {
      // 견본 칸은 오른쪽 클릭으로 그 칸의 색을 바꾼다. 여덟 색 고정으로는
      // 캡처 안의 색을 맞출 수 없어서 열어 두었다.
      if (b.item == ToolbarItem::Swatch || b.item == ToolbarItem::PaletteOpen) {
        HideTooltip();
        POINT anchor{b.rect.left, b.rect.bottom + 4};
        ClientToScreen(hwnd_, &anchor);
        OpenColorPicker(b.item == ToolbarItem::Swatch ? b.index : -1, anchor);
      }
      return;
    }
    // 슬라이더는 누르는 순간이 아니라 놓을 때까지가 한 동작이다.
    if (b.item == ToolbarItem::Smoothing || b.item == ToolbarItem::ThicknessSlider ||
        b.item == ToolbarItem::AlphaSlider) {
      HideTooltip();
      slider_drag_ = button;
      if (b.item == ToolbarItem::Smoothing) {
        DragSmoothing(b, view.x);
      } else if (b.item == ToolbarItem::ThicknessSlider) {
        DragThickness(b, view.x);
      } else {
        DragAlpha(b, view.x);
      }
    } else {
      OnToolbarClick(b);
    }
    return;
  }
  if (!PointInRect(canvas_.Viewport(), view)) {
    return;
  }

  if (text_index_ >= 0) {
    CommitText();
  }

  if (right) {
    // 선택 해제 / 그리던 것 취소
    selected_ = -1;
    has_preview_ = false;
    dragging_ = false;
    crop_dragging_ = false;
    resizing_ = -1;
    Render();
    return;
  }

  const D2D1_POINT_2F doc = canvas_.ViewToDoc(view);
  drag_start_ = doc;
  last_view_ = view;

  if (tool_ == Tool::Crop) {
    crop_dragging_ = true;
    crop_preview_ = Rect{};
    return;
  }

  if (tool_ == Tool::Select) {
    // 핸들이 먼저다. 핸들은 도형 경계 위에 있어서 히트테스트를 먼저 하면
    // 늘 "이동"으로 먹힌다.
    resizing_ = canvas_.HandleAt(view, selected_);
    if (resizing_ >= 0) {
      Doc().BeginInteractive();
      Render();
      return;
    }

    const float tol = 4.0f * canvas_.ViewToDocScale();
    selected_ = Doc().HitTest(doc, tol);
    if (selected_ >= 0) {
      moving_ = selected_;
      move_last_ = doc;
      Doc().BeginInteractive();
    }
    Render();
    return;
  }

  if (tool_ == Tool::Number) {
    // 번호는 드래그가 아니라 한 번 찍는 것이다.
    Shape shape = MakeShape(doc);
    Doc().AddShape(shape);
    selected_ = static_cast<int>(Doc().Shapes().size()) - 1;
    status_ = std::format(L"번호 {} 추가", shape.number);
    // 99에서 멈춘다. 그 위는 동그라미 안에 들어가지 않는다.
    next_number_ = (std::min)(kMaxNumber, next_number_ + 1);
    Render();
    return;
  }

  dragging_ = true;
  has_preview_ = true;
  preview_ = MakeShape(doc);
  Render();
}

void EditorWindow::OnMouseMove(D2D1_POINT_2F view) {
  // 슬라이더를 끄는 동안은 다른 어떤 것도 보지 않는다. 손잡이를 잡은 채
  // 위아래로 벗어나도 끌기가 이어져야 한다 — 보통 슬라이더가 그렇게 움직인다.
  if (slider_drag_ >= 0) {
    // 끄는 도중에 툴바가 다시 짜였으면 번호가 다른 버튼을 가리킬 수 있다.
    // 엉뚱한 자리를 기준으로 값을 계산하느니 그냥 끌기를 놓는다.
    if (static_cast<size_t>(slider_drag_) < buttons_.size()) {
      const Button& b = buttons_[static_cast<size_t>(slider_drag_)];
      if (b.item == ToolbarItem::Smoothing) {
        DragSmoothing(b, view.x);
        return;
      }
      if (b.item == ToolbarItem::ThicknessSlider) {
        DragThickness(b, view.x);
        return;
      }
      if (b.item == ToolbarItem::AlphaSlider) {
        DragAlpha(b, view.x);
        return;
      }
    }
    EndSmoothingDrag();
    return;
  }

  if (!tracking_leave_) {
    // 창을 벗어나는 순간을 알려 달라고 신청한다. 한 번 울리면 끝이라 매번 다시 건다.
    TRACKMOUSEEVENT track{sizeof(TRACKMOUSEEVENT), TME_LEAVE, hwnd_, 0};
    tracking_leave_ = TrackMouseEvent(&track) != FALSE;
  }

  bool tab_close = false;
  const int tab_hover = TabStripVisible() ? TabAt(view, &tab_close) : -1;
  if (tab_hover != hover_tab_ || tab_close != hover_tab_close_) {
    hover_tab_ = tab_hover;
    hover_tab_close_ = tab_close;
    Render();
  }

  const int hover = ButtonAt(view);
  if (hover != hover_button_) {
    hover_button_ = hover;
    // 버튼이 바뀌면 설명도 처음부터 다시 센다.
    HideTooltip();
    if (hover >= 0 && !dragging_ && !panning_) {
      SetTimer(hwnd_, kTooltipTimerId, kTooltipDelayMs, nullptr);
    }
    Render();
  }

  if (panning_) {
    canvas_.Pan(view.x - last_view_.x, view.y - last_view_.y);
    last_view_ = view;
    Render();
    return;
  }

  const D2D1_POINT_2F doc = canvas_.ViewToDoc(view);

  if (crop_dragging_) {
    const Rect area = Doc().EffectiveCrop();
    Rect r{static_cast<int32_t>(std::lround((std::min)(drag_start_.x, doc.x))),
           static_cast<int32_t>(std::lround((std::min)(drag_start_.y, doc.y))),
           static_cast<int32_t>(std::lround((std::max)(drag_start_.x, doc.x))),
           static_cast<int32_t>(std::lround((std::max)(drag_start_.y, doc.y)))};
    crop_preview_ = r.Intersect(area);
    Render();
    return;
  }

  if (resizing_ >= 0 && selected_ >= 0) {
    Shape shape = Doc().Shapes()[static_cast<size_t>(selected_)];
    shape.DragHandle(resizing_, doc);
    Doc().UpdateInteractiveShape(static_cast<size_t>(selected_), shape);
    const Rect b = shape.Bounds();
    status_ = std::format(L"{}×{}", b.Width(), b.Height());
    Render();
    return;
  }

  if (moving_ >= 0) {
    Shape shape = Doc().Shapes()[static_cast<size_t>(moving_)];
    shape.Move(doc.x - move_last_.x, doc.y - move_last_.y);
    move_last_ = doc;
    Doc().UpdateInteractiveShape(static_cast<size_t>(moving_), shape);
    Render();
    return;
  }

  if (dragging_ && has_preview_) {
    preview_.SetDragEnd(doc);
    Render();
    return;
  }

  // 상태줄의 좌표 표시를 갱신한다.
  if (PointInRect(canvas_.Viewport(), view)) {
    status_ = std::format(L"{}, {}", static_cast<int>(doc.x), static_cast<int>(doc.y));
    Render();
  }
}

void EditorWindow::OnMouseUp(D2D1_POINT_2F view) {
  if (slider_drag_ >= 0) {
    EndSmoothingDrag();
    return;
  }

  const D2D1_POINT_2F doc = canvas_.ViewToDoc(view);

  if (crop_dragging_) {
    crop_dragging_ = false;
    if (!crop_preview_.IsEmpty() && crop_preview_.Width() > 4 && crop_preview_.Height() > 4) {
      Doc().SetCrop(crop_preview_);
      canvas_.FitToViewport();
      status_ = std::format(L"{}×{}로 잘랐습니다", crop_preview_.Width(), crop_preview_.Height());
      SetTool(Tool::Select);
    }
    crop_preview_ = Rect{};
    Render();
    return;
  }

  if (resizing_ >= 0) {
    Doc().EndInteractive();
    resizing_ = -1;
    Render();
    return;
  }

  if (moving_ >= 0) {
    Doc().EndInteractive();
    moving_ = -1;
    Render();
    return;
  }

  if (!dragging_ || !has_preview_) {
    return;
  }
  dragging_ = false;
  preview_.SetDragEnd(doc);

  // 너무 작으면 실수로 찍은 것으로 본다 (펜은 점 하나도 의미가 있다).
  const Rect bounds = preview_.Bounds();
  const bool tiny = !IsStrokeKind(preview_.kind) && bounds.Width() < 4 && bounds.Height() < 4;
  if (tiny) {
    has_preview_ = false;
    Render();
    return;
  }

  Doc().AddShape(preview_);
  const int index = static_cast<int>(Doc().Shapes().size()) - 1;
  has_preview_ = false;

  if (preview_.kind == ShapeKind::Text) {
    text_index_ = index;
    selected_ = index;
    status_ = L"글자를 입력하세요 — Esc로 확정";
  } else {
    selected_ = index;
  }
  Render();
}

void EditorWindow::OnKey(WPARAM key) {
  const bool ctrl = (GetKeyState(VK_CONTROL) & 0x8000) != 0;
  const bool shift = (GetKeyState(VK_SHIFT) & 0x8000) != 0;

  if (text_index_ >= 0) {
    // 글자 입력 중에는 편집 키만 받는다.
    if (key == VK_ESCAPE || key == VK_RETURN) {
      CommitText();
      Render();
      return;
    }
    if (key == VK_BACK) {
      Shape shape = Doc().Shapes()[static_cast<size_t>(text_index_)];
      if (!shape.text.empty()) {
        shape.text.pop_back();
        Doc().UpdateInteractiveShape(static_cast<size_t>(text_index_), shape);
        Render();
      }
      return;
    }
    return;
  }

  if (ctrl) {
    uint32_t prev_w = 0, prev_h = 0;
    canvas_.OutputSize(prev_w, prev_h);
    switch (key) {
      case 'Z':
        if (shift ? Doc().Redo() : Doc().Undo()) {
          AfterHistoryChange(prev_w, prev_h);
        }
        return;
      case 'Y':
        if (Doc().Redo()) {
          AfterHistoryChange(prev_w, prev_h);
        }
        return;
      case VK_TAB: {
        // Ctrl+Tab / Ctrl+Shift+Tab — 탭 돌려 보기.
        if (tabs_.size() < 2) {
          return;
        }
        const int count = static_cast<int>(tabs_.size());
        const int step = shift ? -1 : 1;
        ActivateTab(((active_tab_ + step) % count + count) % count);
        return;
      }
      case 'W':
        // Ctrl+W — 지금 탭만 닫는다. 마지막 하나면 창이 닫힌다.
        if (active_tab_ >= 0) {
          CloseTab(active_tab_);
          LayoutToolbar();
          Render();
        }
        return;
      case 'C': DoCopy(); return;
      case 'S':
        if (shift) {
          DoSaveAs();
        } else {
          DoSave();
        }
        return;
      case '0':
        canvas_.FitToViewport();
        Render();
        return;
      case VK_OEM_PLUS:
      case VK_ADD:
        canvas_.SetZoom(canvas_.Zoom() * 1.25f, D2D1::Point2F(0, 0));
        Render();
        return;
      case VK_OEM_MINUS:
      case VK_SUBTRACT:
        canvas_.SetZoom(canvas_.Zoom() / 1.25f, D2D1::Point2F(0, 0));
        Render();
        return;
      default: break;
    }
    return;
  }

  switch (key) {
    case VK_ESCAPE:
      if (selected_ >= 0) {
        selected_ = -1;
        Render();
      } else {
        RequestClose();
      }
      return;
    case VK_DELETE:
    case VK_BACK:
      DeleteSelected();
      return;
    case 'V': SetTool(Tool::Select); return;
    // 같은 키를 다시 누르면 테두리 ⇄ 채우기로 넘어간다.
    case 'R':
      SetTool(tool_ == Tool::Rectangle ? Tool::FilledRectangle : Tool::Rectangle);
      return;
    case 'E':
      SetTool(tool_ == Tool::Ellipse ? Tool::FilledEllipse : Tool::Ellipse);
      return;
    case 'L': SetTool(Tool::Line); return;
    case 'A': SetTool(Tool::Arrow); return;
    case 'P': SetTool(Tool::Pen); return;
    case 'H': SetTool(Tool::Highlighter); return;
    case 'T': SetTool(Tool::Text); return;
    case 'N': SetTool(Tool::Number); return;
    case 'M': SetTool(Tool::Mosaic); return;
    case 'B': SetTool(Tool::Blur); return;
    case 'C': SetTool(Tool::Crop); return;
    case VK_OEM_4:  // [
      SetThickness(thickness_ - (shift ? 5.0f : 1.0f));
      Render();
      return;
    case VK_OEM_6:  // ]
      SetThickness(thickness_ + (shift ? 5.0f : 1.0f));
      Render();
      return;
    default: break;
  }

  if (key >= '1' && key <= '8') {
    {
      const size_t slot = static_cast<size_t>(key - L'1');
      if (slot < palette_.size()) {
        // 견본은 "무슨 색"만 정한다. 맞춰 둔 투명도는 그대로 둔다.
        D2D1_COLOR_F picked = palette_[slot];
        picked.a = color_.a;
        SetColorValue(picked, false);
      }
    }
    Render();
  }
}

void EditorWindow::OnChar(wchar_t ch) {
  if (text_index_ < 0 || ch < 0x20) {
    return;
  }
  Shape shape = Doc().Shapes()[static_cast<size_t>(text_index_)];
  shape.text.push_back(ch);
  Doc().UpdateInteractiveShape(static_cast<size_t>(text_index_), shape);
  Render();
}

void EditorWindow::CommitText() {
  if (text_index_ < 0) {
    return;
  }
  const int index = text_index_;
  text_index_ = -1;
  // 아무것도 입력하지 않았으면 빈 상자를 남기지 않는다.
  if (Doc().Shapes()[static_cast<size_t>(index)].text.empty()) {
    Doc().RemoveShape(static_cast<size_t>(index));
    selected_ = -1;
  }
  status_.clear();
}

void EditorWindow::DeleteSelected() {
  if (selected_ < 0) {
    return;
  }
  Doc().RemoveShape(static_cast<size_t>(selected_));
  selected_ = -1;
  Render();
}

void EditorWindow::AfterHistoryChange(uint32_t prev_w, uint32_t prev_h) {
  selected_ = -1;
  resizing_ = -1;
  text_index_ = -1;
  uint32_t w = 0, h = 0;
  canvas_.OutputSize(w, h);
  // 크롭이나 회전이 되돌려졌으면 화면 배율이 더 이상 맞지 않는다.
  // 이걸 빼먹으면 되돌린 뒤의 마우스 좌표가 전부 어긋난다.
  if (w != prev_w || h != prev_h) {
    canvas_.FitToViewport();
  }
  Render();
}

void EditorWindow::SetTool(Tool tool) {
  if (text_index_ >= 0) {
    CommitText();
  }
  tool_ = tool;
  if (tool != Tool::Select) {
    selected_ = -1;
  }
  Render();
}

int EditorWindow::SelectedStroke() const {
  if (selected_ < 0 || static_cast<size_t>(selected_) >= Doc().Shapes().size()) {
    return -1;
  }
  return IsStrokeKind(Doc().Shapes()[static_cast<size_t>(selected_)].kind) ? selected_ : -1;
}

bool EditorWindow::InPalette(const D2D1_COLOR_F& color) const {
  for (const D2D1_COLOR_F& c : palette_) {
    D2D1_COLOR_F with_alpha = c;
    with_alpha.a = color.a;
    if (SameColor(with_alpha, color)) {
      return true;
    }
  }
  return false;
}

// 설정에서 팔레트·굵기·투명도를 한 번만 읽어 온다. 다듬기와 같은 방식이다
// — 캡처 쪽이 설정의 주인이므로 여기서는 받아만 쓴다.
void EditorWindow::LoadStyleFromSettings() {
  if (style_loaded_) {
    return;
  }
  style_loaded_ = true;

  palette_.clear();
  for (const std::wstring& hex : settings_.palette) {
    D2D1_COLOR_F c{};
    if (ParseHexColor(hex, c)) {
      palette_.push_back(c);
    }
  }
  // 설정이 비어 있거나 깨져 있어도 툴바가 비면 안 된다.
  const std::vector<std::wstring> defaults = DefaultPalette();
  while (palette_.size() < static_cast<size_t>(kPaletteSlots)) {
    D2D1_COLOR_F c{};
    ParseHexColor(defaults[palette_.size()], c);
    palette_.push_back(c);
  }

  recent_colors_.clear();
  for (const std::wstring& hex : settings_.recent_colors) {
    D2D1_COLOR_F c{};
    if (ParseHexColor(hex, c)) {
      recent_colors_.push_back(c);
    }
  }

  thickness_ = (std::max)(kMinThickness, (std::min)(kMaxThickness, settings_.stroke_thickness));
  color_ = palette_.empty() ? D2D1::ColorF(1.0f, 0.231f, 0.188f, 1.0f) : palette_[0];
  color_.a = static_cast<float>((std::max)(0, (std::min)(255, settings_.stroke_alpha))) / 255.0f;
}

void EditorWindow::SetThickness(float value) {
  const float v = (std::max)(kMinThickness, (std::min)(kMaxThickness, value));
  if (std::fabs(v - thickness_) < 0.01f) {
    return;
  }
  thickness_ = v;
  prefs_dirty_ = true;
  status_ = std::format(L"굵기 {:.0f}px", thickness_);

  // 고른 주석이 있으면 거기에도 바로 반영한다. 안 하면 "굵기를 바꿨는데
  // 아무 일도 안 일어난다"가 된다.
  if (selected_ >= 0 && static_cast<size_t>(selected_) < Doc().Shapes().size()) {
    Shape shape = Doc().Shapes()[static_cast<size_t>(selected_)];
    shape.thickness = thickness_;
    shape.font_size = 14.0f + thickness_ * 1.6f;
    shape.block = (std::max)(2, static_cast<int>(6.0f + thickness_ * 1.2f));
    Doc().ReplaceShape(static_cast<size_t>(selected_), shape);
  }
  Render();
}

void EditorWindow::SetAlpha(int value) {
  const int a = (std::max)(0, (std::min)(255, value));
  if (static_cast<int>(color_.a * 255.0f + 0.5f) == a) {
    return;
  }
  color_.a = static_cast<float>(a) / 255.0f;
  prefs_dirty_ = true;
  status_ = std::format(L"투명도 {}%", static_cast<int>(color_.a * 100.0f + 0.5f));
  if (selected_ >= 0 && static_cast<size_t>(selected_) < Doc().Shapes().size()) {
    Shape shape = Doc().Shapes()[static_cast<size_t>(selected_)];
    shape.color = color_;
    Doc().ReplaceShape(static_cast<size_t>(selected_), shape);
  }
  Render();
}

void EditorWindow::SetColorValue(const D2D1_COLOR_F& color, bool remember) {
  color_ = color;
  if (remember) {
    // 최근 목록 앞에 둔다. 같은 색이 이미 있으면 그것을 끌어올린다.
    for (size_t i = 0; i < recent_colors_.size();) {
      if (SameColor(recent_colors_[i], color)) {
        recent_colors_.erase(recent_colors_.begin() + static_cast<ptrdiff_t>(i));
      } else {
        ++i;
      }
    }
    recent_colors_.insert(recent_colors_.begin(), color);
    if (recent_colors_.size() > static_cast<size_t>(kRecentColors)) {
      recent_colors_.resize(static_cast<size_t>(kRecentColors));
    }
    prefs_dirty_ = true;
  }
  status_ = std::format(L"색 {}", FormatHexColor(color_));
  if (selected_ >= 0 && static_cast<size_t>(selected_) < Doc().Shapes().size()) {
    Shape shape = Doc().Shapes()[static_cast<size_t>(selected_)];
    shape.color = color_;
    Doc().ReplaceShape(static_cast<size_t>(selected_), shape);
  }
  Render();
}

void EditorWindow::OpenColorPicker(int slot, POINT anchor) {
  // 팝업이 클릭을 받으려면 캡처를 놓아야 한다 (번호 메뉴와 같은 사정).
  ReleaseCapture();
  slider_drag_ = -1;

  const bool editing_slot = slot >= 0 && static_cast<size_t>(slot) < palette_.size();
  const D2D1_COLOR_F initial = editing_slot ? palette_[static_cast<size_t>(slot)] : color_;

  D2D1_COLOR_F picked{};
  if (!ColorPicker::Show(*d3d_, instance_, hwnd_, initial, recent_colors_, anchor, picked)) {
    Render();
    return;
  }

  if (editing_slot) {
    palette_[static_cast<size_t>(slot)] = picked;
    prefs_dirty_ = true;
  }
  SetColorValue(picked, true);
  SendPrefs();
}

// 바뀐 값을 캡처 프로세스에 돌려보낸다.
//
// 설정 파일은 캡처 쪽만 쓴다 — 둘이 번갈아 덮어쓰면 나중에 저장한 쪽이
// 상대의 변경을 지운다. 바꾼 것만 담으므로 받는 쪽이 나머지를 건드리지 않는다.
void EditorWindow::SendPrefs() {
  if (!prefs_dirty_ || !prefs_) {
    return;
  }
  prefs_dirty_ = false;

  Prefs out;
  out.stroke_smoothing = smoothing_;
  out.stroke_thickness = thickness_;
  out.stroke_alpha = static_cast<int>(color_.a * 255.0f + 0.5f);
  for (const D2D1_COLOR_F& c : palette_) {
    out.palette.push_back(FormatHexColor(c));
  }
  for (const D2D1_COLOR_F& c : recent_colors_) {
    out.recent_colors.push_back(FormatHexColor(c));
  }

  settings_.stroke_thickness = out.stroke_thickness;
  settings_.stroke_alpha = out.stroke_alpha;
  settings_.palette = out.palette;
  settings_.recent_colors = out.recent_colors;
  prefs_(out);
}

void EditorWindow::DragThickness(const Button& button, float x) {
  const D2D1_RECT_F box = ToD2D(button.rect);
  const float knob = kSliderKnob * Scale();
  const float x0 = box.left + knob;
  const float span = (std::max)(1.0f, (box.right - knob) - x0);
  const float t = (std::max)(0.0f, (std::min)(1.0f, (x - x0) / span));
  SetThickness(kMinThickness + t * (kMaxThickness - kMinThickness));
}

void EditorWindow::DragAlpha(const Button& button, float x) {
  const D2D1_RECT_F box = ToD2D(button.rect);
  const float knob = kSliderKnob * Scale();
  const float x0 = box.left + knob;
  const float span = (std::max)(1.0f, (box.right - knob) - x0);
  const float t = (std::max)(0.0f, (std::min)(1.0f, (x - x0) / span));
  SetAlpha(static_cast<int>(t * 255.0f + 0.5f));
}

void EditorWindow::DragSmoothing(const Button& button, float x) {
  const float scale = Scale();
  const float knob_r = kSliderKnob * scale;
  const float x0 = static_cast<float>(button.rect.left) + knob_r;
  const float x1 = static_cast<float>(button.rect.right) - knob_r;
  const float span = (std::max)(1.0f, x1 - x0);
  const int value =
      (std::max)(0, (std::min)(100, static_cast<int>(std::lround((x - x0) / span * 100.0f))));
  if (value == smoothing_ && slider_live_) {
    return;  // 같은 자리를 또 쓰지 않는다
  }
  smoothing_ = value;

  // 고른 자유선이 있으면 끌면서 바로 보여 준다. 숫자만 바뀌고 그림이 그대로면
  // 얼마나 펴지는지 알 수가 없다.
  const int stroke = SelectedStroke();
  if (stroke >= 0) {
    if (!slider_live_) {
      Doc().BeginInteractive();
      slider_live_ = true;
    }
    Shape shape = Doc().Shapes()[static_cast<size_t>(stroke)];
    shape.smoothing = static_cast<float>(smoothing_) / 100.0f;
    Doc().UpdateInteractiveShape(static_cast<size_t>(stroke), shape);
  }

  status_ = std::format(L"자유선 다듬기 {} — {}", smoothing_, SmoothingWord(smoothing_));
  Render();
}

void EditorWindow::EndSmoothingDrag() {
  if (slider_live_) {
    // 끄는 동안의 수십 번을 Undo 한 칸으로 묶는다.
    Doc().EndInteractive();
    slider_live_ = false;
  }
  slider_drag_ = -1;
  // 다음에 열 때도, 다음 캡처에서도 같은 값으로 시작하도록 앱에 돌려준다.
  settings_.stroke_smoothing = smoothing_;
  if (prefs_) {
    prefs_(smoothing_);
  }
  Render();
}

void EditorWindow::OnToolbarClick(Button button) {
  bool is_tool = false;
  const Tool tool = ToolForItem(button.item, is_tool);
  if (is_tool) {
    SetTool(tool);
    return;
  }

  switch (button.item) {
    case ToolbarItem::PaletteOpen: {
      POINT anchor{button.rect.left, button.rect.bottom + 4};
      ClientToScreen(hwnd_, &anchor);
      OpenColorPicker(-1, anchor);
      return;
    }

    // 자주 쓰는 굵기를 차례로 돈다. 슬라이더로 아무 값이나 줄 수 있지만,
    // 3px·8px 같은 흔한 값은 한 번에 닿는 편이 빠르다.
    case ToolbarItem::ThicknessDot: {
      static const float kPresets[] = {1.0f, 2.0f, 3.0f, 5.0f, 8.0f, 12.0f, 20.0f};
      float next = kPresets[0];
      for (const float v : kPresets) {
        if (v > thickness_ + 0.01f) {
          next = v;
          break;
        }
      }
      SetThickness(next);
      SendPrefs();
      return;
    }

    case ToolbarItem::Swatch:
      // 견본은 "무슨 색"만 정한다. 맞춰 둔 투명도는 그대로 둔다.
      // (SetColorValue가 고른 주석에도 바로 반영하고 다시 그린다)
      if (static_cast<size_t>(button.index) < palette_.size()) {
        D2D1_COLOR_F picked = palette_[static_cast<size_t>(button.index)];
        picked.a = color_.a;
        SetColorValue(picked, false);
      }
      return;

    case ToolbarItem::Thickness:
      // 예전 고정 굵기 견본. 지금은 배치하지 않지만, 저장된 레이아웃이나
      // 외부에서 들어오는 경우를 위해 남겨 둔다.
      SetThickness(kThickness[(std::min)(button.index, kThicknessCount - 1)]);
      if (selected_ >= 0) {
        Shape shape = Doc().Shapes()[static_cast<size_t>(selected_)];
        shape.thickness = thickness_;
        Doc().ReplaceShape(static_cast<size_t>(selected_), shape);
      }
      Render();
      return;

    case ToolbarItem::RotateLeft:
      Doc().Rotate(-90);
      canvas_.FitToViewport();
      Render();
      return;

    case ToolbarItem::RotateRight:
      Doc().Rotate(90);
      canvas_.FitToViewport();
      Render();
      return;

    case ToolbarItem::Undo: {
      uint32_t w = 0, h = 0;
      canvas_.OutputSize(w, h);
      if (Doc().Undo()) {
        AfterHistoryChange(w, h);
      }
      return;
    }

    case ToolbarItem::Redo: {
      uint32_t w = 0, h = 0;
      canvas_.OutputSize(w, h);
      if (Doc().Redo()) {
        AfterHistoryChange(w, h);
      }
      return;
    }

    case ToolbarItem::Copy: DoCopy(); return;
    case ToolbarItem::Save: DoSave(); return;
    case ToolbarItem::SaveAs: DoSaveAs(); return;
    case ToolbarItem::Close: RequestClose(); return;

    case ToolbarItem::NumberValue: {
      // 번호 주석을 골라 둔 상태면 그 번호를 고치고, 아니면 다음에 찍을 번호를 정한다.
      const bool on_number =
          selected_ >= 0 && static_cast<size_t>(selected_) < Doc().Shapes().size() &&
          Doc().Shapes()[static_cast<size_t>(selected_)].kind == ShapeKind::Number;
      ShowNumberMenu(on_number ? selected_ : -1);
      return;
    }
    default: return;
  }
}

// ---------------------------------------------------------------------------
// 출력
// ---------------------------------------------------------------------------

void EditorWindow::DoCopy() {
  if (text_index_ >= 0) {
    CommitText();
  }
  CpuImage image;
  if (!canvas_.Export(image) || !deliver_) {
    status_ = L"복사 실패";
    Render();
    return;
  }
  const uint32_t w = image.width, h = image.height;
  deliver_(std::move(image), L"편집 결과", true, false, L"");
  Doc().MarkClean();
  status_ = std::format(L"{}×{} 클립보드에 복사했습니다", w, h);
  Render();
}

void EditorWindow::DoSave() {
  if (text_index_ >= 0) {
    CommitText();
  }
  CpuImage image;
  if (!canvas_.Export(image) || !deliver_) {
    status_ = L"저장 실패";
    Render();
    return;
  }
  const uint32_t w = image.width, h = image.height;
  deliver_(std::move(image), L"편집 결과", settings_.copy_to_clipboard, true, L"");
  Doc().MarkClean();
  status_ = std::format(L"{}×{} 저장했습니다", w, h);
  Render();
}

void EditorWindow::DoSaveAs() {
  if (text_index_ >= 0) {
    CommitText();
  }

  // 툴바 버튼에서 들어오면 마우스 캡처를 쥔 채다. 그대로 모달 창을 띄우면
  // 그 창이 마우스를 못 받는다.
  ReleaseCapture();

  // 대화상자를 먼저 띄운다. 취소할지도 모르는데 수십 MB를 미리 구워 둘 이유가 없다.
  std::wstring path;
  if (!AskSavePath(hwnd_, settings_, path)) {
    return;
  }

  CpuImage image;
  if (!canvas_.Export(image) || !deliver_) {
    QC_ERROR(L"편집 결과를 내보내지 못했습니다");
    status_ = L"저장 실패";
    Render();
    return;
  }
  const uint32_t w = image.width, h = image.height;
  // 클립보드는 건드리지 않는다. 사용자가 고른 건 "파일로 저장"이다.
  deliver_(std::move(image), L"편집 결과", false, true, path);
  Doc().MarkClean();
  status_ = std::format(L"{}×{} — {}", w, h, FileNameOf(path));
  QC_INFO(L"다른 이름으로 저장 — {}", path);
  Render();
}

void EditorWindow::ShowNumberMenu(int shape_index) {
  // 툴바 버튼에서 들어오면 마우스 캡처를 쥔 채다. 캡처를 안 놓으면 팝업 메뉴가
  // 클릭을 못 받아 아무것도 고를 수 없다.
  ReleaseCapture();

  HMENU menu = CreatePopupMenu();
  if (menu == nullptr) {
    return;
  }

  const bool editing = shape_index >= 0 &&
                       static_cast<size_t>(shape_index) < Doc().Shapes().size();
  const int current =
      editing ? Doc().Shapes()[static_cast<size_t>(shape_index)].number : next_number_;

  for (int n = 1; n <= kMaxNumber; ++n) {
    UINT flags = MF_STRING;
    // 99개를 한 줄로 세우면 화면을 넘어간다. 20개마다 칸을 나눠 가로로 편다.
    if (n > 1 && ((n - 1) % 20) == 0) {
      flags |= MF_MENUBARBREAK;
    }
    if (n == current) {
      flags |= MF_CHECKED;
    }
    AppendMenuW(menu, flags, static_cast<UINT_PTR>(n), std::to_wstring(n).c_str());
  }

  // 메뉴가 떠 있는 동안 툴팁이 남아 있으면 그 위에 겹쳐 보인다.
  HideTooltip();
  Render();

  POINT pt{};
  GetCursorPos(&pt);
  SetForegroundWindow(hwnd_);
  const int picked = static_cast<int>(TrackPopupMenu(
      menu, TPM_RETURNCMD | TPM_NONOTIFY | TPM_LEFTALIGN | TPM_TOPALIGN, pt.x, pt.y, 0, hwnd_,
      nullptr));
  DestroyMenu(menu);
  if (picked <= 0) {
    return;  // 메뉴 밖을 눌러 닫았다
  }

  if (editing) {
    Shape shape = Doc().Shapes()[static_cast<size_t>(shape_index)];
    shape.number = picked;
    Doc().ReplaceShape(static_cast<size_t>(shape_index), shape);
    status_ = std::format(L"번호를 {}로 바꿨습니다", picked);
  } else {
    next_number_ = picked;
    status_ = std::format(L"다음 번호 {}", picked);
  }
  Render();
}

void EditorWindow::HideTooltip() {
  tooltip_visible_ = false;
  if (hwnd_ != nullptr) {
    KillTimer(hwnd_, kTooltipTimerId);
  }
}

void EditorWindow::DrawTooltip() {
  if (!tooltip_visible_ || hover_button_ < 0 ||
      static_cast<size_t>(hover_button_) >= buttons_.size()) {
    return;
  }
  const Button& button = buttons_[static_cast<size_t>(hover_button_)];
  // 슬라이더는 index가 아니라 지금 값으로 설명한다. 끌 때마다 툴바를 다시
  // 짜지 않으려고 값을 버튼에 박아 두지 않았다.
  const int tip_index =
      button.item == ToolbarItem::Smoothing       ? smoothing_
      : button.item == ToolbarItem::ThicknessSlider ? static_cast<int>(thickness_ + 0.5f)
      : button.item == ToolbarItem::ThicknessDot    ? static_cast<int>(thickness_ + 0.5f)
      : button.item == ToolbarItem::AlphaSlider     ? static_cast<int>(color_.a * 100.0f + 0.5f)
                                                    : button.index;
  const TipText tip = TipFor(button.item, tip_index, next_number_);
  if (tip.title.empty()) {
    return;
  }
  // 전역 단축키에 빼앗긴 조합은 알려 주지 않는다 — 눌러도 여기까지 오지 않는다.
  std::wstring title = tip.title;
  if (tip.key != 0 && !TakenByGlobalHotkey(settings_, tip.modifiers, tip.key)) {
    title += L"  (" + FormatHotkey(tip.modifiers, tip.key) + L")";
  }

  IDWriteFactory* dwrite = renderer_.DWriteFactory();
  const float scale = Scale();
  IDWriteTextFormat* title_format = renderer_.TextFormat(12.0f * scale, true);
  IDWriteTextFormat* detail_format = renderer_.TextFormat(11.0f * scale, false);
  if (dwrite == nullptr || title_format == nullptr || detail_format == nullptr) {
    return;
  }

  // 상자 크기는 글자를 재 봐야 안다. DrawText로는 잴 수 없어서 레이아웃을 만든다.
  const float wrap_at = 340.0f * scale;
  ComPtr<IDWriteTextLayout> title_layout;
  ComPtr<IDWriteTextLayout> detail_layout;
  auto measure = [&](const std::wstring& text, IDWriteTextFormat* format,
                     ComPtr<IDWriteTextLayout>& layout) -> D2D1_SIZE_F {
    if (text.empty() ||
        FAILED(dwrite->CreateTextLayout(text.c_str(), static_cast<UINT32>(text.size()), format,
                                        wrap_at, 1000.0f, layout.GetAddressOf()))) {
      return D2D1::SizeF(0.0f, 0.0f);
    }
    DWRITE_TEXT_METRICS metrics{};
    layout->GetMetrics(&metrics);
    return D2D1::SizeF(metrics.width, metrics.height);
  };

  const D2D1_SIZE_F title_size = measure(title, title_format, title_layout);
  const D2D1_SIZE_F detail_size = measure(tip.detail, detail_format, detail_layout);
  if (title_layout == nullptr) {
    return;
  }

  const float pad_x = 10.0f * scale;
  const float pad_y = 7.0f * scale;
  const float gap = detail_layout != nullptr ? 3.0f * scale : 0.0f;
  const float box_w = (std::max)(title_size.width, detail_size.width) + pad_x * 2.0f;
  const float box_h = title_size.height + gap + detail_size.height + pad_y * 2.0f;

  RECT client{};
  GetClientRect(hwnd_, &client);
  // 버튼 바로 아래 가운데. 오른쪽 끝 버튼은 상자가 창을 넘으므로 안으로 밀어 넣는다.
  const float margin = 4.0f * scale;
  float x = (static_cast<float>(button.rect.left) + static_cast<float>(button.rect.right) -
             box_w) * 0.5f;
  x = (std::min)(x, static_cast<float>(client.right) - box_w - margin);
  x = (std::max)(x, margin);
  const float y = static_cast<float>(button.rect.bottom) + 6.0f * scale;

  ID2D1DeviceContext* ctx = renderer_.Context();
  ctx->SetTransform(D2D1::Matrix3x2F::Identity());
  const D2D1_ROUNDED_RECT box =
      D2D1::RoundedRect(D2D1::RectF(x, y, x + box_w, y + box_h), 6.0f * scale, 6.0f * scale);
  ctx->FillRoundedRectangle(box, renderer_.Brush(kTooltipBack));
  ctx->DrawRoundedRectangle(box, renderer_.Brush(kTooltipEdge), 1.0f);

  ctx->DrawTextLayout(D2D1::Point2F(x + pad_x, y + pad_y), title_layout.Get(),
                      renderer_.Brush(kIconColor));
  if (detail_layout != nullptr) {
    ctx->DrawTextLayout(D2D1::Point2F(x + pad_x, y + pad_y + title_size.height + gap),
                        detail_layout.Get(), renderer_.Brush(kIconDim));
  }
}

bool EditorWindow::ConfirmDiscard() {
  const int answer = MessageBoxW(hwnd_, L"저장하지 않은 편집 내용이 있습니다.\n버리고 계속할까요?",
                                 L"quriCapture 편집", MB_YESNO | MB_ICONWARNING);
  return answer == IDYES;
}

void EditorWindow::RequestClose() {
  if (text_index_ >= 0) {
    CommitText();
  }

  // 창을 닫는 건 탭 전부를 닫는 것이다. 탭마다 따로 물으면 여덟 번을 물어야
  // 하므로 몇 개가 걸려 있는지 한 번에 말하고 한 번만 묻는다.
  int dirty = 0;
  for (const auto& tab : tabs_) {
    if (tab->document.Dirty()) {
      ++dirty;
    }
  }
  if (dirty > 0) {
    const std::wstring text =
        dirty == 1 ? std::wstring(L"저장하지 않은 편집 내용이 있습니다.\n버리고 닫을까요?")
                   : std::format(L"저장하지 않은 탭이 {}개 있습니다.\n모두 버리고 닫을까요?",
                                 dirty);
    if (MessageBoxW(hwnd_, text.c_str(), L"quriCapture 편집", MB_YESNO | MB_ICONWARNING) !=
        IDYES) {
      return;
    }
  }

  ShowWindow(hwnd_, SW_HIDE);
  // 창은 남기고 내용만 비운다. 다음 캡처에서 창 생성 비용을 아낀다.
  tabs_.clear();
  active_tab_ = -1;
  empty_document_.Reset(CpuImage{});
  canvas_.Attach(&renderer_, &empty_document_);
  canvas_.ReleaseResources();
  tab_rects_.clear();
  tab_close_rects_.clear();
  selected_ = -1;
  text_index_ = -1;
  has_preview_ = false;
  hover_tab_ = -1;
  NotifyEmpty();
}

// ---------------------------------------------------------------------------
// 렌더링
// ---------------------------------------------------------------------------

void EditorWindow::Render() {
  if (!renderer_.IsReady() || hwnd_ == nullptr) {
    return;
  }
  renderer_.Begin();

  if (Doc().IsValid()) {
    const Rect* crop = crop_dragging_ ? &crop_preview_ : nullptr;
    canvas_.Render(has_preview_ ? &preview_ : nullptr, selected_, crop);
  } else {
    renderer_.Context()->Clear(kToolbarBack);
  }

  DrawTabs();
  DrawToolbar();
  DrawStatus();
  DrawTooltip();  // 맨 나중에 — 그림 위에 겹쳐 떠야 한다
  renderer_.End();
}

void EditorWindow::DrawToolbar() {
  ID2D1DeviceContext* ctx = renderer_.Context();
  ctx->SetTransform(D2D1::Matrix3x2F::Identity());

  const float scale = Scale();
  const float bar_h = kToolbarHeight * scale;
  RECT client{};
  GetClientRect(hwnd_, &client);

  const float strip = TabStripHeight();
  ctx->FillRectangle(D2D1::RectF(0, strip, static_cast<float>(client.right), strip + bar_h),
                     renderer_.Brush(kToolbarBack));

  for (size_t i = 0; i < buttons_.size(); ++i) {
    const Button& b = buttons_[i];
    const D2D1_RECT_F box = ToD2D(b.rect);

    // 슬라이더는 버튼이 아니다. 네모 바탕을 깔면 눌리는 것처럼 보인다.
    const bool slider_hot = static_cast<int>(i) == hover_button_ || slider_drag_ == static_cast<int>(i);
    if (b.item == ToolbarItem::Smoothing) {
      DrawSmoothingSlider(b, slider_hot);
      continue;
    }
    if (b.item == ToolbarItem::ThicknessSlider) {
      DrawThicknessSlider(b, slider_hot);
      continue;
    }
    if (b.item == ToolbarItem::AlphaSlider) {
      DrawAlphaSlider(b, slider_hot);
      continue;
    }

    bool is_tool = false;
    const Tool tool = ToolForItem(b.item, is_tool);
    const bool active = (is_tool && tool == tool_) ||
                        (b.item == ToolbarItem::Swatch && b.index < static_cast<int>(palette_.size()) &&
                         SameColor(palette_[static_cast<size_t>(b.index)], color_)) ||
                        (b.item == ToolbarItem::PaletteOpen && !InPalette(color_));
    const bool hovered = static_cast<int>(i) == hover_button_;

    if (active || hovered) {
      const D2D1_ROUNDED_RECT rr = D2D1::RoundedRect(box, 5.0f * scale, 5.0f * scale);
      ctx->FillRoundedRectangle(rr, renderer_.Brush(active ? kActive : kHover));
      if (active) {
        ctx->DrawRoundedRectangle(rr, renderer_.Brush(kAccent), 1.2f);
      }
    }

    // 되돌리기/다시하기는 할 수 없을 때 흐리게 보여 준다.
    D2D1_COLOR_F color = kIconColor;
    if (b.item == ToolbarItem::Undo && !Doc().CanUndo()) {
      color = kIconDim;
    } else if (b.item == ToolbarItem::Redo && !Doc().CanRedo()) {
      color = kIconDim;
    }
    DrawIcon(b, box, color);
  }
}

void EditorWindow::DrawSmoothingSlider(const Button& button, bool hovered) {
  ID2D1DeviceContext* ctx = renderer_.Context();
  const float scale = Scale();
  // 펜·형광펜을 쥐고 있거나 자유선을 골라 둔 때만 지금 영향을 준다. 그 밖에는
  // 흐리게 — 눌러도 되지만 "다음에 그릴 자유선"에만 먹는다는 뜻이다.
  const bool live =
      tool_ == Tool::Pen || tool_ == Tool::Highlighter || SelectedStroke() >= 0;
  const D2D1_COLOR_F fill = live ? kAccent : kIconDim;
  const D2D1_RECT_F box = ToD2D(button.rect);
  const float cy = (box.top + box.bottom) * 0.5f;
  // 손잡이가 양 끝에서 홈 밖으로 나가지 않도록 안쪽으로 물려 둔다.
  const float knob_r = kSliderKnob * scale;
  const float x0 = box.left + knob_r;
  const float x1 = box.right - knob_r;
  const float span = (std::max)(1.0f, x1 - x0);
  const float t = static_cast<float>(smoothing_) / 100.0f;
  const float knob_x = x0 + span * t;

  const float track_h = 3.0f * scale;
  // 지나온 쪽은 강조색, 남은 쪽은 흐리게. 어디까지 왔는지 한눈에 보인다.
  const D2D1_ROUNDED_RECT rest = D2D1::RoundedRect(
      D2D1::RectF(x0, cy - track_h * 0.5f, x1, cy + track_h * 0.5f), track_h, track_h);
  ctx->FillRoundedRectangle(rest, renderer_.Brush(kIconDim));
  if (knob_x > x0 + 0.5f) {
    const D2D1_ROUNDED_RECT done = D2D1::RoundedRect(
        D2D1::RectF(x0, cy - track_h * 0.5f, knob_x, cy + track_h * 0.5f), track_h, track_h);
    ctx->FillRoundedRectangle(done, renderer_.Brush(fill));
  }

  ctx->FillEllipse(D2D1::Ellipse(D2D1::Point2F(knob_x, cy), knob_r, knob_r),
                   renderer_.Brush(hovered && live ? kAccent
                                                   : (live ? kIconColor : kIconDim)));
  ctx->DrawEllipse(D2D1::Ellipse(D2D1::Point2F(knob_x, cy), knob_r, knob_r),
                   renderer_.Brush(kToolbarBack), 1.5f * scale);

  // 숫자는 홈 오른쪽 바깥에 — rect 안에 넣으면 그 위에서 끌 때 값이 튄다.
  IDWriteTextFormat* format = renderer_.TextFormat(11.0f * scale, false);
  if (format != nullptr) {
    const std::wstring text = std::to_wstring(smoothing_);
    const D2D1_RECT_F where =
        D2D1::RectF(box.right + 3.0f * scale, box.top, box.right + kSliderValueW * scale,
                    box.bottom);
    format->SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
    ctx->DrawTextW(text.c_str(), static_cast<UINT32>(text.size()), format, where,
                   renderer_.Brush(hovered ? kIconColor : kIconDim));
    format->SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_NEAR);
  }
}

void EditorWindow::DrawThicknessSlider(const Button& button, bool hovered) {
  ID2D1DeviceContext* ctx = renderer_.Context();
  const float scale = Scale();
  const D2D1_RECT_F box = ToD2D(button.rect);
  const float cy = (box.top + box.bottom) * 0.5f;
  const float knob_r = kSliderKnob * scale;
  const float x0 = box.left + knob_r;
  const float x1 = box.right - knob_r;
  const float span = (std::max)(1.0f, x1 - x0);
  const float t = (thickness_ - kMinThickness) / (kMaxThickness - kMinThickness);
  const float knob_x = x0 + span * (std::max)(0.0f, (std::min)(1.0f, t));

  const float track_h = 3.0f * scale;
  ctx->FillRoundedRectangle(
      D2D1::RoundedRect(D2D1::RectF(x0, cy - track_h * 0.5f, x1, cy + track_h * 0.5f), track_h,
                        track_h),
      renderer_.Brush(kIconDim));
  if (knob_x > x0 + 0.5f) {
    ctx->FillRoundedRectangle(
        D2D1::RoundedRect(D2D1::RectF(x0, cy - track_h * 0.5f, knob_x, cy + track_h * 0.5f),
                          track_h, track_h),
        renderer_.Brush(kAccent));
  }
  ctx->FillEllipse(D2D1::Ellipse(D2D1::Point2F(knob_x, cy), knob_r, knob_r),
                   renderer_.Brush(hovered ? kAccent : kIconColor));
  ctx->DrawEllipse(D2D1::Ellipse(D2D1::Point2F(knob_x, cy), knob_r, knob_r),
                   renderer_.Brush(kToolbarBack), 1.5f * scale);

  // 숫자는 홈 오른쪽 바깥에 — rect 안에 넣으면 그 위에서 끌 때 값이 튄다.
  if (IDWriteTextFormat* format = renderer_.TextFormat(11.0f * scale, false)) {
    const std::wstring text = std::format(L"{:.0f}", thickness_);
    format->SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
    ctx->DrawTextW(text.c_str(), static_cast<UINT32>(text.size()), format,
                   D2D1::RectF(box.right + 4.0f * scale, box.top,
                               box.right + kSliderValueW * scale, box.bottom),
                   renderer_.Brush(hovered ? kIconColor : kIconDim));
    format->SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_NEAR);
  }
}

void EditorWindow::DrawAlphaSlider(const Button& button, bool hovered) {
  ID2D1DeviceContext* ctx = renderer_.Context();
  const float scale = Scale();
  const D2D1_RECT_F box = ToD2D(button.rect);
  const float cy = (box.top + box.bottom) * 0.5f;
  const float knob_r = kSliderKnob * scale;
  const float x0 = box.left + knob_r;
  const float x1 = box.right - knob_r;
  const float span = (std::max)(1.0f, x1 - x0);
  const float a = (std::max)(0.0f, (std::min)(1.0f, color_.a));
  const float knob_x = x0 + span * a;

  // 홈 바탕에 체커보드를 깐다. 툴바에 슬라이더가 셋이라 글자 없이도 서로
  // 구분돼야 하고, 어두운 바탕에서는 "검정에 가까운 색"과 "투명"이
  // 체커보드 없이는 구분되지 않는다.
  const float track_h = 7.0f * scale;
  const D2D1_RECT_F track = D2D1::RectF(x0, cy - track_h * 0.5f, x1, cy + track_h * 0.5f);
  const float cell = 3.5f * scale;
  ctx->FillRectangle(track, renderer_.Brush(D2D1::ColorF(0.60f, 0.60f, 0.60f, 1.0f)));
  {
    ID2D1SolidColorBrush* dark = renderer_.Brush(D2D1::ColorF(0.40f, 0.40f, 0.40f, 1.0f));
    int row = 0;
    for (float y = track.top; y < track.bottom; y += cell, ++row) {
      for (float x = track.left + ((row % 2 == 0) ? 0.0f : cell); x < track.right;
           x += cell * 2.0f) {
        ctx->FillRectangle(D2D1::RectF(x, y, (std::min)(x + cell, track.right),
                                       (std::min)(y + cell, track.bottom)),
                           dark);
      }
    }
  }
  // 지나온 쪽만 지금 색으로 덮는다. 오른쪽으로 갈수록 진해진다.
  if (knob_x > x0 + 0.5f) {
    D2D1_COLOR_F opaque = color_;
    opaque.a = 1.0f;
    ctx->FillRectangle(D2D1::RectF(x0, track.top, knob_x, track.bottom),
                       renderer_.Brush(opaque));
  }
  ctx->DrawRectangle(track, renderer_.Brush(kIconColor, 0.25f), 1.0f);

  ctx->FillEllipse(D2D1::Ellipse(D2D1::Point2F(knob_x, cy), knob_r, knob_r),
                   renderer_.Brush(hovered ? kAccent : kIconColor));
  ctx->DrawEllipse(D2D1::Ellipse(D2D1::Point2F(knob_x, cy), knob_r, knob_r),
                   renderer_.Brush(kToolbarBack), 1.5f * scale);

  if (IDWriteTextFormat* format = renderer_.TextFormat(11.0f * scale, false)) {
    const std::wstring text = std::format(L"{}%", static_cast<int>(a * 100.0f + 0.5f));
    format->SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
    ctx->DrawTextW(text.c_str(), static_cast<UINT32>(text.size()), format,
                   D2D1::RectF(box.right + 4.0f * scale, box.top,
                               box.right + kAlphaValueW * scale, box.bottom),
                   renderer_.Brush(hovered ? kIconColor : kIconDim));
    format->SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_NEAR);
  }
}

void EditorWindow::DrawIcon(const Button& button, const D2D1_RECT_F& box,
                            const D2D1_COLOR_F& color) {
  const ToolbarItem item = button.item;
  ID2D1DeviceContext* ctx = renderer_.Context();
  const float scale = Scale();
  const float inset = 8.0f * scale;
  const D2D1_RECT_F in =
      D2D1::RectF(box.left + inset, box.top + inset, box.right - inset, box.bottom - inset);
  const float cx = (box.left + box.right) * 0.5f;
  const float cy = (box.top + box.bottom) * 0.5f;
  const float w = 1.6f * scale;
  ID2D1SolidColorBrush* brush = renderer_.Brush(color);

  auto text_icon = [&](const wchar_t* glyph, float size) {
    IDWriteTextFormat* format = renderer_.TextFormat(size * scale, true);
    if (format == nullptr) {
      return;
    }
    format->SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER);
    format->SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
    ctx->DrawTextW(glyph, static_cast<UINT32>(wcslen(glyph)), format, box, brush);
    format->SetTextAlignment(DWRITE_TEXT_ALIGNMENT_LEADING);
    format->SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_NEAR);
  };

  switch (item) {
    case ToolbarItem::ToolSelect: {
      // 커서 모양 삼각형
      ComPtr<ID2D1Factory> factory;
      ctx->GetFactory(factory.GetAddressOf());
      ComPtr<ID2D1PathGeometry> geo;
      if (SUCCEEDED(factory->CreatePathGeometry(geo.GetAddressOf()))) {
        ComPtr<ID2D1GeometrySink> sink;
        if (SUCCEEDED(geo->Open(sink.GetAddressOf()))) {
          sink->BeginFigure(D2D1::Point2F(in.left, in.top), D2D1_FIGURE_BEGIN_FILLED);
          sink->AddLine(D2D1::Point2F(in.left, in.bottom));
          sink->AddLine(D2D1::Point2F(in.left + (in.right - in.left) * 0.35f,
                                      in.bottom - (in.bottom - in.top) * 0.30f));
          sink->AddLine(D2D1::Point2F(in.right, in.top + (in.bottom - in.top) * 0.55f));
          sink->EndFigure(D2D1_FIGURE_END_CLOSED);
          sink->Close();
          ctx->FillGeometry(geo.Get(), brush);
        }
      }
      return;
    }

    case ToolbarItem::ToolRectangle:
      ctx->DrawRectangle(in, brush, w);
      return;

    // 속을 채운 사각형. 테두리만 그리는 쪽과 한눈에 구분돼야 하므로
    // 안쪽을 통째로 칠한다.
    case ToolbarItem::ToolFilledRectangle:
      ctx->FillRectangle(in, brush);
      return;

    case ToolbarItem::ToolEllipse:
      ctx->DrawEllipse(D2D1::Ellipse(D2D1::Point2F(cx, cy), (in.right - in.left) * 0.5f,
                                     (in.bottom - in.top) * 0.5f),
                       brush, w);
      return;

    case ToolbarItem::ToolFilledEllipse:
      ctx->FillEllipse(D2D1::Ellipse(D2D1::Point2F(cx, cy), (in.right - in.left) * 0.5f,
                                     (in.bottom - in.top) * 0.5f),
                       brush);
      return;

    case ToolbarItem::ToolLine:
      ctx->DrawLine(D2D1::Point2F(in.left, in.bottom), D2D1::Point2F(in.right, in.top), brush, w);
      return;

    case ToolbarItem::ToolArrow: {
      const D2D1_POINT_2F from = D2D1::Point2F(in.left, in.bottom);
      const D2D1_POINT_2F to = D2D1::Point2F(in.right, in.top);
      ctx->DrawLine(from, to, brush, w);
      // 작은 화살촉 두 선
      ctx->DrawLine(to, D2D1::Point2F(to.x - 5.0f * scale, to.y), brush, w);
      ctx->DrawLine(to, D2D1::Point2F(to.x, to.y + 5.0f * scale), brush, w);
      return;
    }

    case ToolbarItem::ToolPen: {
      const float h = in.bottom - in.top;
      ctx->DrawLine(D2D1::Point2F(in.left, in.bottom), D2D1::Point2F(in.left + h * 0.4f, in.top),
                    brush, w);
      ctx->DrawLine(D2D1::Point2F(in.left + h * 0.4f, in.top),
                    D2D1::Point2F(in.right, in.bottom - h * 0.3f), brush, w);
      return;
    }

    case ToolbarItem::ToolHighlighter:
      ctx->FillRectangle(D2D1::RectF(in.left, cy - 3.0f * scale, in.right, cy + 3.0f * scale),
                         renderer_.Brush(color, 0.55f));
      return;

    case ToolbarItem::ToolText:
      text_icon(L"T", 15.0f);
      return;

    case ToolbarItem::ToolNumber:
      ctx->DrawEllipse(D2D1::Ellipse(D2D1::Point2F(cx, cy), (in.right - in.left) * 0.5f,
                                     (in.bottom - in.top) * 0.5f),
                       brush, w);
      text_icon(L"1", 10.0f);
      return;

    case ToolbarItem::NumberValue: {
      // 다음에 찍을 번호를 그대로 보여 준다. 두 자리도 동그라미 안에 들어가야 한다.
      const std::wstring text = std::to_wstring(next_number_);
      ctx->DrawEllipse(D2D1::Ellipse(D2D1::Point2F(cx, cy), (box.right - box.left) * 0.36f,
                                     (box.bottom - box.top) * 0.36f),
                       brush, w);
      text_icon(text.c_str(), text.size() > 1 ? 9.0f : 11.0f);
      return;
    }

    case ToolbarItem::ToolMosaic: {
      const float cell = (in.right - in.left) / 3.0f;
      for (int r = 0; r < 3; ++r) {
        for (int c = 0; c < 3; ++c) {
          if (((r + c) % 2) != 0) {
            continue;
          }
          ctx->FillRectangle(D2D1::RectF(in.left + c * cell, in.top + r * cell,
                                         in.left + (c + 1) * cell, in.top + (r + 1) * cell),
                             brush);
        }
      }
      return;
    }

    case ToolbarItem::ToolBlur: {
      const float r = (in.right - in.left) * 0.5f;
      for (int i = 3; i >= 1; --i) {
        const float f = static_cast<float>(i) / 3.0f;
        ctx->FillEllipse(D2D1::Ellipse(D2D1::Point2F(cx, cy), r * f, r * f),
                         renderer_.Brush(color, 0.30f));
      }
      return;
    }

    case ToolbarItem::ToolCrop: {
      const float o = 3.0f * scale;
      ctx->DrawLine(D2D1::Point2F(in.left + o, in.top), D2D1::Point2F(in.left + o, in.bottom - o),
                    brush, w);
      ctx->DrawLine(D2D1::Point2F(in.left, in.bottom - o),
                    D2D1::Point2F(in.right - o, in.bottom - o), brush, w);
      ctx->DrawLine(D2D1::Point2F(in.right - o, in.top + o), D2D1::Point2F(in.right - o, in.bottom),
                    brush, w);
      ctx->DrawLine(D2D1::Point2F(in.left + o, in.top + o), D2D1::Point2F(in.right, in.top + o),
                    brush, w);
      return;
    }

    case ToolbarItem::RotateLeft:
    case ToolbarItem::RotateRight: {
      const bool left = item == ToolbarItem::RotateLeft;
      const float r = (in.right - in.left) * 0.5f;
      ComPtr<ID2D1Factory> factory;
      ctx->GetFactory(factory.GetAddressOf());
      ComPtr<ID2D1PathGeometry> geo;
      if (SUCCEEDED(factory->CreatePathGeometry(geo.GetAddressOf()))) {
        ComPtr<ID2D1GeometrySink> sink;
        if (SUCCEEDED(geo->Open(sink.GetAddressOf()))) {
          const D2D1_POINT_2F start = D2D1::Point2F(cx - r, cy);
          const D2D1_POINT_2F end = D2D1::Point2F(cx + r, cy);
          sink->BeginFigure(start, D2D1_FIGURE_BEGIN_HOLLOW);
          sink->AddArc(D2D1::ArcSegment(end, D2D1::SizeF(r, r), 0.0f,
                                        D2D1_SWEEP_DIRECTION_CLOCKWISE,
                                        D2D1_ARC_SIZE_SMALL));
          sink->EndFigure(D2D1_FIGURE_END_OPEN);
          sink->Close();
          ctx->DrawGeometry(geo.Get(), brush, w);
        }
      }
      // 끝에 꺾쇠로 방향 표시
      const float tipx = left ? cx - r : cx + r;
      const float d = 4.0f * scale;
      ctx->DrawLine(D2D1::Point2F(tipx, cy), D2D1::Point2F(tipx + (left ? d : -d), cy - d), brush,
                    w);
      ctx->DrawLine(D2D1::Point2F(tipx, cy), D2D1::Point2F(tipx + (left ? d : -d), cy + d), brush,
                    w);
      return;
    }

    case ToolbarItem::Undo:
    case ToolbarItem::Redo: {
      const bool undo = item == ToolbarItem::Undo;
      const float d = 4.0f * scale;
      const float tipx = undo ? in.left : in.right;
      ctx->DrawLine(D2D1::Point2F(in.left, cy), D2D1::Point2F(in.right, cy), brush, w);
      ctx->DrawLine(D2D1::Point2F(tipx, cy), D2D1::Point2F(tipx + (undo ? d : -d), cy - d), brush,
                    w);
      ctx->DrawLine(D2D1::Point2F(tipx, cy), D2D1::Point2F(tipx + (undo ? d : -d), cy + d), brush,
                    w);
      return;
    }

    case ToolbarItem::Copy: {
      const float o = 3.0f * scale;
      ctx->DrawRectangle(D2D1::RectF(in.left, in.top, in.right - o, in.bottom - o), brush, w);
      ctx->DrawRectangle(D2D1::RectF(in.left + o, in.top + o, in.right, in.bottom), brush, w);
      return;
    }

    case ToolbarItem::Save: {
      const float d = 4.0f * scale;
      ctx->DrawLine(D2D1::Point2F(cx, in.top), D2D1::Point2F(cx, in.bottom - d), brush, w);
      ctx->DrawLine(D2D1::Point2F(cx, in.bottom - d), D2D1::Point2F(cx - d, in.bottom - d * 2),
                    brush, w);
      ctx->DrawLine(D2D1::Point2F(cx, in.bottom - d), D2D1::Point2F(cx + d, in.bottom - d * 2),
                    brush, w);
      ctx->DrawLine(D2D1::Point2F(in.left, in.bottom), D2D1::Point2F(in.right, in.bottom), brush,
                    w);
      return;
    }

    case ToolbarItem::SaveAs: {
      // 저장 아이콘에 점 세 개를 붙였다. 창이 하나 더 뜬다는 뜻의 흔한 표시다.
      const float d = 3.5f * scale;
      const float ax = cx - 2.5f * scale;
      ctx->DrawLine(D2D1::Point2F(ax, in.top), D2D1::Point2F(ax, in.bottom - d), brush, w);
      ctx->DrawLine(D2D1::Point2F(ax, in.bottom - d), D2D1::Point2F(ax - d, in.bottom - d * 2),
                    brush, w);
      ctx->DrawLine(D2D1::Point2F(ax, in.bottom - d), D2D1::Point2F(ax + d, in.bottom - d * 2),
                    brush, w);
      ctx->DrawLine(D2D1::Point2F(in.left, in.bottom), D2D1::Point2F(in.right, in.bottom), brush,
                    w);
      const float r = 1.1f * scale;
      for (int i = 0; i < 3; ++i) {
        ctx->FillEllipse(
            D2D1::Ellipse(D2D1::Point2F(in.right, in.top + r + i * r * 3.2f), r, r), brush);
      }
      return;
    }

    case ToolbarItem::Close:
      ctx->DrawLine(D2D1::Point2F(in.left, in.top), D2D1::Point2F(in.right, in.bottom), brush, w);
      ctx->DrawLine(D2D1::Point2F(in.right, in.top), D2D1::Point2F(in.left, in.bottom), brush, w);
      return;

    case ToolbarItem::Swatch:
    case ToolbarItem::PaletteOpen: {
      // 견본은 아이콘 색이 아니라 자기 색으로 칠한다. 팔레트 단추는
      // "지금 색"을 보여 준다.
      const bool is_open_button = item == ToolbarItem::PaletteOpen;
      D2D1_COLOR_F fill = color_;
      if (!is_open_button) {
        fill = static_cast<size_t>(button.index) < palette_.size()
                   ? palette_[static_cast<size_t>(button.index)]
                   : D2D1_COLOR_F{0, 0, 0, 1};
      }
      const D2D1_RECT_F inner =
          D2D1::RectF(box.left + 3.0f * scale, box.top + 3.0f * scale, box.right - 3.0f * scale,
                      box.bottom - 3.0f * scale);
      const D2D1_ROUNDED_RECT rr = D2D1::RoundedRect(inner, 3.0f * scale, 3.0f * scale);
      // 반투명한 색은 체커보드가 비쳐야 그렇다는 것을 알 수 있다.
      if (fill.a < 0.99f) {
        const float cell = 4.0f * scale;
        ctx->FillRectangle(inner, renderer_.Brush(D2D1::ColorF(0.60f, 0.60f, 0.60f, 1.0f)));
        ID2D1SolidColorBrush* dark = renderer_.Brush(D2D1::ColorF(0.40f, 0.40f, 0.40f, 1.0f));
        int row = 0;
        for (float y = inner.top; y < inner.bottom; y += cell, ++row) {
          for (float x = inner.left + ((row % 2 == 0) ? 0.0f : cell); x < inner.right;
               x += cell * 2.0f) {
            ctx->FillRectangle(D2D1::RectF(x, y, (std::min)(x + cell, inner.right),
                                           (std::min)(y + cell, inner.bottom)),
                               dark);
          }
        }
      }
      ctx->FillRoundedRectangle(rr, renderer_.Brush(fill));
      ctx->DrawRoundedRectangle(rr, renderer_.Brush(D2D1_COLOR_F{1, 1, 1, 0.35f}), 1.0f);
      if (is_open_button) {
        // 오른쪽 아래에 작은 꺾쇠로 "열린다"는 표시.
        const float bx = inner.right - 2.0f * scale;
        const float by = inner.bottom - 2.0f * scale;
        ID2D1SolidColorBrush* mark = renderer_.Brush(D2D1_COLOR_F{1, 1, 1, 1});
        ctx->DrawLine(D2D1::Point2F(bx - 5.0f * scale, by), D2D1::Point2F(bx, by), mark,
                      1.4f * scale);
        ctx->DrawLine(D2D1::Point2F(bx, by - 5.0f * scale), D2D1::Point2F(bx, by), mark,
                      1.4f * scale);
      }
      return;
    }

    case ToolbarItem::ThicknessDot:
    case ToolbarItem::Thickness: {
      // 실제 굵기를 점 크기로 보여 준다. 버튼보다 커지지 않게 자른다.
      const float limit = (box.bottom - box.top) * 0.5f - 3.0f * scale;
      const float r = (std::min)(limit, thickness_ * 0.5f * scale + 1.0f);
      ctx->FillEllipse(D2D1::Ellipse(D2D1::Point2F(cx, cy), r, r), brush);
      return;
    }

    default:
      return;
  }
}

void EditorWindow::DrawStatus() {
  ID2D1DeviceContext* ctx = renderer_.Context();
  ctx->SetTransform(D2D1::Matrix3x2F::Identity());

  RECT client{};
  GetClientRect(hwnd_, &client);
  const float scale = Scale();
  const float status_h = kStatusHeight * scale;
  const float top = static_cast<float>(client.bottom) - status_h;

  ctx->FillRectangle(
      D2D1::RectF(0, top, static_cast<float>(client.right), static_cast<float>(client.bottom)),
      renderer_.Brush(kStatusBack));

  IDWriteTextFormat* format = renderer_.TextFormat(11.0f * scale, false);
  if (format == nullptr) {
    return;
  }
  const Rect crop = Doc().EffectiveCrop();
  uint32_t ow = static_cast<uint32_t>(crop.Width());
  uint32_t oh = static_cast<uint32_t>(crop.Height());
  if ((Doc().Rotation() % 180) != 0) {
    std::swap(ow, oh);
  }

  const std::wstring tabs_text =
      tabs_.size() > 1 ? std::format(L"탭 {}/{} · ", active_tab_ + 1, tabs_.size())
                       : std::wstring{};
  const std::wstring left_text =
      std::format(L"  {}{} · {}×{} · {:.0f}% · 주석 {}개{}", tabs_text, ToolName(tool_), ow, oh,
                  canvas_.Zoom() * 100.0f, Doc().Shapes().size(),
                  Doc().Dirty() ? L" · 저장 안 됨" : L"");
  ctx->DrawTextW(left_text.c_str(), static_cast<UINT32>(left_text.size()), format,
                 D2D1::RectF(0, top + 4.0f * scale, static_cast<float>(client.right) * 0.6f,
                             static_cast<float>(client.bottom)),
                 renderer_.Brush(kIconDim));

  if (!status_.empty()) {
    format->SetTextAlignment(DWRITE_TEXT_ALIGNMENT_TRAILING);
    ctx->DrawTextW(status_.c_str(), static_cast<UINT32>(status_.size()), format,
                   D2D1::RectF(static_cast<float>(client.right) * 0.4f, top + 4.0f * scale,
                               static_cast<float>(client.right) - 8.0f * scale,
                               static_cast<float>(client.bottom)),
                   renderer_.Brush(kIconColor));
    format->SetTextAlignment(DWRITE_TEXT_ALIGNMENT_LEADING);
  }
}

}  // namespace qc

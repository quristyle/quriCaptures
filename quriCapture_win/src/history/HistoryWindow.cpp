#include "history/HistoryWindow.h"

#include <windowsx.h>  // GET_X_LPARAM

#include <algorithm>
#include <format>

#include "app/AppIcon.h"
#include "common/Logger.h"

namespace qc {
namespace {

constexpr wchar_t kHistoryClass[] = L"quriCaptureHistory";

constexpr int kPad = 12;
constexpr int kCellW = 180;
constexpr int kThumbH = 116;
constexpr int kCaptionH = 34;
constexpr int kCellH = kThumbH + kCaptionH;

constexpr COLORREF kBack = RGB(28, 30, 34);
constexpr COLORREF kCell = RGB(40, 43, 48);
constexpr COLORREF kCellHover = RGB(52, 56, 62);
constexpr COLORREF kAccent = RGB(59, 130, 246);
constexpr COLORREF kText = RGB(228, 230, 234);
constexpr COLORREF kTextDim = RGB(150, 155, 162);

enum MenuCommand : int {
  kMenuEdit = 1,
  kMenuCopy,
  kMenuSave,
  kMenuPin,
  kMenuFolder,
  kMenuDelete,
};

void FillRectColor(HDC dc, const RECT& rect, COLORREF color) {
  HBRUSH brush = CreateSolidBrush(color);
  FillRect(dc, &rect, brush);
  DeleteObject(brush);
}

}  // namespace

HistoryWindow::~HistoryWindow() {
  if (hwnd_ != nullptr) {
    HWND hwnd = hwnd_;
    hwnd_ = nullptr;
    DestroyWindow(hwnd);
  }
  if (font_ != nullptr) {
    DeleteObject(font_);
    font_ = nullptr;
  }
}

void HistoryWindow::Attach(HINSTANCE instance, HistoryStore* store, ActionFn action) {
  instance_ = instance;
  store_ = store;
  action_ = std::move(action);
}

bool HistoryWindow::IsOpen() const {
  return hwnd_ != nullptr && IsWindowVisible(hwnd_);
}

void HistoryWindow::Refresh() {
  if (hwnd_ == nullptr) {
    return;
  }
  if (store_ != nullptr && selected_ >= static_cast<int>(store_->Count())) {
    selected_ = store_->Count() > 0 ? static_cast<int>(store_->Count()) - 1 : -1;
  }
  UpdateScroll();
  InvalidateRect(hwnd_, nullptr, FALSE);
}

bool HistoryWindow::EnsureWindow() {
  if (hwnd_ != nullptr) {
    return true;
  }
  if (instance_ == nullptr) {
    return false;
  }

  static bool registered = false;
  if (!registered) {
    WNDCLASSEXW wc{};
    wc.cbSize = sizeof(wc);
    wc.style = CS_DBLCLKS;
    wc.lpfnWndProc = &HistoryWindow::StaticWndProc;
    wc.hInstance = instance_;
    wc.hCursor = LoadCursorW(nullptr, IDC_ARROW);
    wc.hbrBackground = nullptr;
    wc.lpszClassName = kHistoryClass;
    wc.hIcon = AppIconLarge(instance_);
    wc.hIconSm = AppIconSmall(instance_);
    registered = RegisterClassExW(&wc) != 0;
    if (!registered) {
      QC_WARN(L"히스토리 창 클래스를 등록하지 못했습니다");
      return false;
    }
  }

  const int client_w = kPad + (kCellW + kPad) * 4;
  const int client_h = kPad + (kCellH + kPad) * 3;
  RECT frame{0, 0, client_w, client_h};
  AdjustWindowRectEx(&frame, WS_OVERLAPPEDWINDOW, FALSE, 0);

  hwnd_ = CreateWindowExW(0, kHistoryClass, L"quriCapture — 최근 캡처", WS_OVERLAPPEDWINDOW,
                          CW_USEDEFAULT, CW_USEDEFAULT, frame.right - frame.left,
                          frame.bottom - frame.top, nullptr, nullptr, instance_, this);
  if (hwnd_ == nullptr) {
    QC_WARN(L"히스토리 창을 만들지 못했습니다");
    return false;
  }

  if (font_ == nullptr) {
    font_ = CreateFontW(-12, 0, 0, 0, FW_NORMAL, FALSE, FALSE, FALSE, DEFAULT_CHARSET,
                        OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS, CLEARTYPE_QUALITY,
                        DEFAULT_PITCH | FF_DONTCARE, L"Segoe UI");
  }
  return true;
}

void HistoryWindow::Show() {
  if (!EnsureWindow()) {
    return;
  }
  UpdateScroll();
  ShowWindow(hwnd_, SW_SHOW);
  SetForegroundWindow(hwnd_);
  InvalidateRect(hwnd_, nullptr, FALSE);
}

void HistoryWindow::Close() {
  if (hwnd_ != nullptr) {
    ShowWindow(hwnd_, SW_HIDE);  // 파괴하지 않고 숨긴다 — 다시 열 때 빠르다
  }
}

LRESULT CALLBACK HistoryWindow::StaticWndProc(HWND hwnd, UINT message, WPARAM wparam,
                                              LPARAM lparam) {
  HistoryWindow* self = nullptr;
  if (message == WM_NCCREATE) {
    auto* create = reinterpret_cast<CREATESTRUCTW*>(lparam);
    self = static_cast<HistoryWindow*>(create->lpCreateParams);
    SetWindowLongPtrW(hwnd, GWLP_USERDATA, reinterpret_cast<LONG_PTR>(self));
    self->hwnd_ = hwnd;
  } else {
    self = reinterpret_cast<HistoryWindow*>(GetWindowLongPtrW(hwnd, GWLP_USERDATA));
  }
  if (self != nullptr) {
    return self->HandleMessage(hwnd, message, wparam, lparam);
  }
  return DefWindowProcW(hwnd, message, wparam, lparam);
}

LRESULT HistoryWindow::HandleMessage(HWND hwnd, UINT message, WPARAM wparam, LPARAM lparam) {
  switch (message) {
    case WM_PAINT:
      Paint();
      return 0;

    case WM_ERASEBKGND:
      return 1;

    case WM_SIZE:
      UpdateScroll();
      InvalidateRect(hwnd, nullptr, FALSE);
      return 0;

    case WM_MOUSEMOVE: {
      const POINT pt{GET_X_LPARAM(lparam), GET_Y_LPARAM(lparam)};
      const int cell = CellAt(pt);
      if (cell != hover_) {
        hover_ = cell;
        InvalidateRect(hwnd, nullptr, FALSE);
      }
      return 0;
    }

    case WM_MOUSELEAVE:
      hover_ = -1;
      InvalidateRect(hwnd, nullptr, FALSE);
      return 0;

    case WM_LBUTTONDOWN: {
      const POINT pt{GET_X_LPARAM(lparam), GET_Y_LPARAM(lparam)};
      selected_ = CellAt(pt);
      InvalidateRect(hwnd, nullptr, FALSE);
      return 0;
    }

    case WM_LBUTTONDBLCLK: {
      const POINT pt{GET_X_LPARAM(lparam), GET_Y_LPARAM(lparam)};
      selected_ = CellAt(pt);
      if (selected_ >= 0) {
        Invoke(HistoryAction::Edit);
      }
      return 0;
    }

    case WM_RBUTTONUP: {
      const POINT pt{GET_X_LPARAM(lparam), GET_Y_LPARAM(lparam)};
      const int cell = CellAt(pt);
      if (cell >= 0) {
        selected_ = cell;
        InvalidateRect(hwnd, nullptr, FALSE);
        POINT screen = pt;
        ClientToScreen(hwnd, &screen);
        ShowMenu(screen);
      }
      return 0;
    }

    case WM_COMMAND:
      switch (LOWORD(wparam)) {
        case kMenuEdit: Invoke(HistoryAction::Edit); break;
        case kMenuCopy: Invoke(HistoryAction::Copy); break;
        case kMenuSave: Invoke(HistoryAction::Save); break;
        case kMenuPin: Invoke(HistoryAction::Pin); break;
        case kMenuFolder: Invoke(HistoryAction::OpenFolder); break;
        case kMenuDelete: Invoke(HistoryAction::Delete); break;
        default: break;
      }
      return 0;

    case WM_MOUSEWHEEL: {
      const int delta = GET_WHEEL_DELTA_WPARAM(wparam);
      scroll_ -= delta / WHEEL_DELTA * (kCellH / 2);
      UpdateScroll();
      InvalidateRect(hwnd, nullptr, FALSE);
      return 0;
    }

    case WM_VSCROLL: {
      SCROLLINFO info{};
      info.cbSize = sizeof(info);
      info.fMask = SIF_ALL;
      GetScrollInfo(hwnd, SB_VERT, &info);
      switch (LOWORD(wparam)) {
        case SB_LINEUP: scroll_ -= kCellH / 2; break;
        case SB_LINEDOWN: scroll_ += kCellH / 2; break;
        case SB_PAGEUP: scroll_ -= info.nPage; break;
        case SB_PAGEDOWN: scroll_ += info.nPage; break;
        case SB_THUMBTRACK:
        case SB_THUMBPOSITION: scroll_ = info.nTrackPos; break;
        default: break;
      }
      UpdateScroll();
      InvalidateRect(hwnd, nullptr, FALSE);
      return 0;
    }

    case WM_KEYDOWN: {
      const bool ctrl = (GetKeyState(VK_CONTROL) & 0x8000) != 0;
      switch (wparam) {
        case VK_ESCAPE: Close(); break;
        case VK_RETURN: Invoke(HistoryAction::Edit); break;
        case VK_DELETE: Invoke(HistoryAction::Delete); break;
        case VK_LEFT: MoveSelection(-1); break;
        case VK_RIGHT: MoveSelection(1); break;
        case VK_UP: MoveSelection(-Columns()); break;
        case VK_DOWN: MoveSelection(Columns()); break;
        case 'C': if (ctrl) Invoke(HistoryAction::Copy); break;
        case 'S': if (ctrl) Invoke(HistoryAction::Save); break;
        default: break;
      }
      return 0;
    }

    case WM_CLOSE:
      Close();
      return 0;

    case WM_DESTROY:
      hwnd_ = nullptr;
      return 0;

    default:
      break;
  }
  return DefWindowProcW(hwnd, message, wparam, lparam);
}

int HistoryWindow::Columns() const {
  RECT client{};
  GetClientRect(hwnd_, &client);
  const int usable = (std::max)(static_cast<int>(client.right) - kPad, kCellW + kPad);
  return (std::max)(1, usable / (kCellW + kPad));
}

RECT HistoryWindow::CellRect(int index) const {
  const int columns = Columns();
  const int row = index / columns;
  const int col = index % columns;
  const int x = kPad + col * (kCellW + kPad);
  const int y = kPad + row * (kCellH + kPad) - scroll_;
  return RECT{x, y, x + kCellW, y + kCellH};
}

int HistoryWindow::CellAt(POINT client) const {
  if (store_ == nullptr) {
    return -1;
  }
  for (size_t i = 0; i < store_->Count(); ++i) {
    const RECT cell = CellRect(static_cast<int>(i));
    if (PtInRect(&cell, client)) {
      return static_cast<int>(i);
    }
  }
  return -1;
}

void HistoryWindow::UpdateScroll() {
  if (hwnd_ == nullptr || store_ == nullptr) {
    return;
  }
  RECT client{};
  GetClientRect(hwnd_, &client);

  const int columns = Columns();
  const int rows = (static_cast<int>(store_->Count()) + columns - 1) / columns;
  const int content = kPad + rows * (kCellH + kPad);
  const int page = client.bottom;

  scroll_ = (std::clamp)(scroll_, 0, (std::max)(0, content - page));

  SCROLLINFO info{};
  info.cbSize = sizeof(info);
  info.fMask = SIF_RANGE | SIF_PAGE | SIF_POS;
  info.nMin = 0;
  info.nMax = (std::max)(0, content - 1);
  info.nPage = static_cast<UINT>(page);
  info.nPos = scroll_;
  SetScrollInfo(hwnd_, SB_VERT, &info, TRUE);
}

void HistoryWindow::MoveSelection(int delta) {
  if (store_ == nullptr || store_->Count() == 0) {
    return;
  }
  const int count = static_cast<int>(store_->Count());
  selected_ = (std::clamp)(selected_ < 0 ? 0 : selected_ + delta, 0, count - 1);

  // 고른 칸이 화면 밖이면 따라 내려간다.
  const RECT cell = CellRect(selected_);
  RECT client{};
  GetClientRect(hwnd_, &client);
  if (cell.top < 0) {
    scroll_ += cell.top - kPad;
  } else if (cell.bottom > client.bottom) {
    scroll_ += cell.bottom - client.bottom + kPad;
  }
  UpdateScroll();
  InvalidateRect(hwnd_, nullptr, FALSE);
}

void HistoryWindow::Invoke(HistoryAction action) {
  if (!action_ || store_ == nullptr || selected_ < 0 ||
      selected_ >= static_cast<int>(store_->Count())) {
    return;
  }
  action_(static_cast<size_t>(selected_), action);
}

void HistoryWindow::ShowMenu(POINT screen) {
  HMENU menu = CreatePopupMenu();
  if (menu == nullptr) {
    return;
  }
  AppendMenuW(menu, MF_STRING, kMenuEdit, L"편집\tEnter");
  AppendMenuW(menu, MF_STRING, kMenuCopy, L"복사\tCtrl+C");
  AppendMenuW(menu, MF_STRING, kMenuSave, L"다른 이름으로 저장\tCtrl+S");
  AppendMenuW(menu, MF_STRING, kMenuPin, L"화면에 고정");
  AppendMenuW(menu, MF_SEPARATOR, 0, nullptr);
  AppendMenuW(menu, MF_STRING, kMenuFolder, L"파일 위치 열기");
  AppendMenuW(menu, MF_STRING, kMenuDelete, L"목록에서 지우기\tDelete");

  SetForegroundWindow(hwnd_);
  const int command =
      TrackPopupMenu(menu, TPM_RETURNCMD | TPM_RIGHTBUTTON, screen.x, screen.y, 0, hwnd_, nullptr);
  DestroyMenu(menu);
  if (command > 0) {
    SendMessageW(hwnd_, WM_COMMAND, static_cast<WPARAM>(command), 0);
  }
}

void HistoryWindow::Paint() {
  PAINTSTRUCT ps{};
  HDC screen_dc = BeginPaint(hwnd_, &ps);

  RECT client{};
  GetClientRect(hwnd_, &client);

  // 이중 버퍼. 썸네일이 여러 장이라 바로 그리면 스크롤할 때 깜빡인다.
  HDC dc = CreateCompatibleDC(screen_dc);
  HBITMAP buffer = CreateCompatibleBitmap(screen_dc, client.right, client.bottom);
  HGDIOBJ old_bitmap = SelectObject(dc, buffer);
  HGDIOBJ old_font = SelectObject(dc, font_);

  FillRectColor(dc, client, kBack);
  SetBkMode(dc, TRANSPARENT);
  SetStretchBltMode(dc, HALFTONE);

  if (store_ == nullptr || store_->Count() == 0) {
    SetTextColor(dc, kTextDim);
    RECT text = client;
    DrawTextW(dc, L"아직 캡처한 것이 없습니다", -1, &text,
              DT_CENTER | DT_VCENTER | DT_SINGLELINE);
  }

  for (size_t i = 0; store_ != nullptr && i < store_->Count(); ++i) {
    const RECT cell = CellRect(static_cast<int>(i));
    if (cell.bottom < 0 || cell.top > client.bottom) {
      continue;  // 화면 밖은 그리지 않는다
    }

    const bool is_selected = static_cast<int>(i) == selected_;
    FillRectColor(dc, cell, static_cast<int>(i) == hover_ ? kCellHover : kCell);
    if (is_selected) {
      HBRUSH accent = CreateSolidBrush(kAccent);
      FrameRect(dc, &cell, accent);
      DeleteObject(accent);
    }

    const HistoryEntry& entry = store_->Entries()[i];
    if (entry.thumb.IsValid()) {
      BITMAPINFO info{};
      info.bmiHeader.biSize = sizeof(info.bmiHeader);
      info.bmiHeader.biWidth = static_cast<LONG>(entry.thumb.width);
      info.bmiHeader.biHeight = -static_cast<LONG>(entry.thumb.height);
      info.bmiHeader.biPlanes = 1;
      info.bmiHeader.biBitCount = 32;
      info.bmiHeader.biCompression = BI_RGB;

      // 칸 안에 비율을 지켜 넣는다.
      const float sx = static_cast<float>(kCellW - 16) / entry.thumb.width;
      const float sy = static_cast<float>(kThumbH - 16) / entry.thumb.height;
      const float s = (std::min)({sx, sy, 1.0f});
      const int w = (std::max)(1, static_cast<int>(entry.thumb.width * s));
      const int h = (std::max)(1, static_cast<int>(entry.thumb.height * s));
      const int x = cell.left + (kCellW - w) / 2;
      const int y = cell.top + (kThumbH - h) / 2;

      SetBrushOrgEx(dc, 0, 0, nullptr);
      StretchDIBits(dc, x, y, w, h, 0, 0, static_cast<int>(entry.thumb.width),
                    static_cast<int>(entry.thumb.height), entry.thumb.pixels.data(), &info,
                    DIB_RGB_COLORS, SRCCOPY);
    }

    RECT caption{cell.left + 8, cell.top + kThumbH, cell.right - 8, cell.top + kThumbH + 16};
    SetTextColor(dc, kText);
    const std::wstring when =
        std::format(L"{:02}:{:02}:{:02}", entry.time.wHour, entry.time.wMinute, entry.time.wSecond);
    DrawTextW(dc, when.c_str(), -1, &caption, DT_LEFT | DT_SINGLELINE | DT_VCENTER);

    RECT sub{caption.left, caption.bottom, caption.right, caption.bottom + 16};
    SetTextColor(dc, kTextDim);
    const std::wstring size = std::format(L"{}×{}{}", entry.width, entry.height,
                                          entry.owned ? L"" : L"  ·  저장됨");
    DrawTextW(dc, size.c_str(), -1, &sub, DT_LEFT | DT_SINGLELINE | DT_VCENTER);
  }

  BitBlt(screen_dc, 0, 0, client.right, client.bottom, dc, 0, 0, SRCCOPY);

  SelectObject(dc, old_font);
  SelectObject(dc, old_bitmap);
  DeleteObject(buffer);
  DeleteDC(dc);
  EndPaint(hwnd_, &ps);
}

}  // namespace qc

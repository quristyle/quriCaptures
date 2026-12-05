#pragma once

#include <windows.h>

#include <functional>
#include <memory>
#include <string>
#include <vector>

#include "app/Settings.h"
#include "capture/CaptureTypes.h"
#include "editor/Canvas.h"
#include "editor/Document.h"
#include "render/WindowRenderer.h"

namespace qc {

class D3DContext;

// 사용자가 고르는 도구.
enum class Tool {
  Select,
  Rectangle,
  FilledRectangle,
  Ellipse,
  FilledEllipse,
  Line,
  Arrow,
  Pen,
  Highlighter,
  Text,
  Number,
  Mosaic,
  Blur,
  Crop,
};

// 툴바에 놓이는 것. 도구 외에 즉시 실행되는 동작도 섞여 있다.
enum class ToolbarItem {
  ToolSelect,
  ToolRectangle,
  ToolFilledRectangle,
  ToolEllipse,
  ToolFilledEllipse,
  ToolLine,
  ToolArrow,
  ToolPen,
  ToolHighlighter,
  ToolText,
  ToolNumber,
  NumberValue,  // 다음에 찍을 번호 (클릭하면 1~99 목록)
  Smoothing,    // 자유선 다듬기 슬라이더 (펜·형광펜일 때만 나온다)
  ToolMosaic,
  ToolBlur,
  ToolCrop,
  RotateLeft,
  RotateRight,
  Undo,
  Redo,
  Copy,
  Save,
  SaveAs,
  Close,
  Separator,
  Swatch,          // 색 견본 (index로 구분) — 오른쪽 클릭으로 색을 바꾼다
  PaletteOpen,     // 색 선택기를 연다 (지금 색을 고친다)
  ThicknessDot,    // 지금 굵기를 보여 주는 점 (눌러서 흔한 값으로 돈다)
  ThicknessSlider, // 굵기 1~48 연속
  AlphaSlider,     // 투명도 0~100%
};

// ---------------------------------------------------------------------------
// 주석 편집 창.
//
// 모달이 아니다. 앱의 메시지 루프를 막지 않으므로 에디터를 열어 둔 채로도
// 단축키 캡처가 계속 동작한다. (선택 오버레이는 짧게 끝나므로 모달이지만
// 에디터는 몇 분씩 열려 있을 수 있다)
//
// 창은 한 개만 쓰고 재사용한다. 캡처마다 창을 띄우면 스왑체인과 이미지가
// 개수만큼 쌓여 메모리 예산(6.2)을 바로 넘긴다.
// ---------------------------------------------------------------------------
class EditorWindow {
 public:
  // 완성된 이미지를 앱의 저장/복사 경로로 넘기는 통로.
  // 에디터는 "복사"와 "저장"을 따로 두므로 어느 쪽인지 알려 준다.
  // path가 비어 있으면 앱이 설정대로 파일 이름을 짓는다. 비어 있지 않으면
  // 사용자가 직접 고른 경로이므로 그대로 쓴다 ("다른 이름으로 저장").
  using DeliverFn = std::function<void(CpuImage image, const std::wstring& what, bool clipboard,
                                       bool file, const std::wstring& path)>;

  // 에디터 안에서 바꾼 값 중 다음에도 그대로 쓰여야 하는 것을 앱에 돌려준다.
  // 에디터는 설정의 복사본만 들고 있어서 직접 저장하면 앱 쪽이 낡아진다.
  // 전에는 다듬기 값 하나만 돌려보냈다. 팔레트와 굵기·투명도까지 생기면서
  // 묶어 보낸다 — 바꾼 것만 담으므로 받는 쪽이 나머지를 덮어쓰지 않는다.
  struct Prefs {
    int stroke_smoothing = -1;      // -1이면 "바꾸지 않았다"
    float stroke_thickness = -1.0f;
    int stroke_alpha = -1;
    std::vector<std::wstring> palette;        // 비어 있으면 바꾸지 않았다
    std::vector<std::wstring> recent_colors;  // 〃
  };
  using PrefsFn = std::function<void(const Prefs& prefs)>;

  // 열린 탭이 하나도 남지 않았을 때 불린다 (창은 숨긴 뒤다).
  //
  // 편집 창이 따로 떨어진 프로세스로 사는 지금은 이 순간이 "할 일이 없어졌다"는
  // 뜻이다. 호스트는 여기서 프로세스를 접는다 — 빈 창을 띄워 둔 채로 D3D
  // 디바이스와 스왑체인을 들고 있을 이유가 없다.
  //
  // 창을 닫는 흐름 한가운데에서 불리므로, 받는 쪽은 바로 무언가를 부수지 말고
  // PostMessage로 미뤄야 한다.
  using IdleFn = std::function<void()>;

  ~EditorWindow();

  void Attach(D3DContext& d3d, HINSTANCE instance, DeliverFn deliver, PrefsFn prefs = {},
              IdleFn idle = {});
  void Shutdown();

  // 캡처 이미지를 새 탭으로 열고 창을 띄운다. 이미 열려 있으면 탭이 하나 늘고
  // 그 탭이 앞으로 나온다 — 먼저 캡처한 것은 그대로 남는다.
  //
  // image는 참조로 받는다. 창을 띄우기로 확정한 뒤에야 가져가므로, 실패해서
  // false를 돌려줄 때 호출자는 이미지를 그대로 다시 쓸 수 있다 (수십 MB짜리를
  // 방어적으로 복사하지 않기 위한 약속).
  bool Open(CpuImage& image, const Settings& settings);

  bool IsOpen() const;
  HWND Hwnd() const { return hwnd_; }

  // 열려 있는 탭 전부의 이미지 바이트 합. 메모리 예산 계산에 쓴다.
  size_t ImageBytes() const;

  // 유휴 자원 반납 시 호출 — 닫혀 있을 때만 스왑체인을 놓는다.
  void ReleaseRenderer();

 private:
  struct Button {
    ToolbarItem item = ToolbarItem::Separator;
    int index = 0;  // Swatch/Thickness용
    Rect rect{};
  };

  // 탭 하나 = 캡처 한 장.
  //
  // 문서뿐 아니라 "그 탭을 떠날 때 보고 있던 상태"까지 같이 들고 있다. 탭을
  // 오갈 때마다 줌과 스크롤, 고른 주석이 초기화되면 작업하던 자리를 매번 다시
  // 찾아야 한다.
  //
  // Canvas가 활성 문서를 가리키는 포인터를 들고 있으므로, 벡터가 커지면서
  // 원소를 옮겨 버리면 그 포인터가 허공을 가리킨다. 그래서 unique_ptr로 담아
  // 문서의 주소를 고정한다.
  struct Tab {
    Document document;
    std::wstring title;
    Canvas::ViewState view{};
    int selected = -1;
    int text_index = -1;
  };

  static LRESULT CALLBACK StaticWndProc(HWND hwnd, UINT message, WPARAM wparam, LPARAM lparam);
  LRESULT HandleMessage(UINT message, WPARAM wparam, LPARAM lparam);

  // 활성 탭의 문서. 탭이 하나도 없을 때를 위해 빈 문서를 하나 들고 있는다 —
  // 호출부마다 널 검사를 넣는 것보다 낫다.
  Document& Doc();
  const Document& Doc() const;

  // 탭 전환. 떠나는 탭의 보던 상태를 저장하고 들어가는 탭의 것을 되살린다.
  void ActivateTab(int index);
  // 닫아도 될지 묻고(편집 중이면) 닫는다. 마지막 탭을 닫으면 창이 숨는다.
  bool CloseTab(int index);
  // 탭 줄은 탭이 둘 이상일 때만 나온다. 한 장만 열었을 때 30px을 버리지 않는다.
  bool TabStripVisible() const { return tabs_.size() > 1; }
  float TabStripHeight() const;
  void LayoutTabs();
  void DrawTabs();
  // 커서 아래 탭 번호. 없으면 -1. close_hit은 닫기 단추를 집었는지.
  int TabAt(D2D1_POINT_2F view, bool* close_hit = nullptr) const;

  bool EnsureWindow();
  bool EnsureRenderer();
  void LayoutToolbar();
  void Render();
  void DrawToolbar();
  void DrawIcon(const Button& button, const D2D1_RECT_F& box, const D2D1_COLOR_F& color);
  // 자유선 다듬기 슬라이더. 아이콘이 아니라 홈·채운 부분·손잡이·숫자를 그린다.
  void DrawSmoothingSlider(const Button& button, bool hovered);
  void DrawThicknessSlider(const Button& button, bool hovered);
  void DrawAlphaSlider(const Button& button, bool hovered);
  void DrawStatus();
  // 커서가 머문 버튼의 설명. 툴바 바로 아래에 띄운다.
  void DrawTooltip();
  // 떠 있는 설명을 치우고 대기 중인 타이머도 끈다. 다시 그리지는 않는다.
  void HideTooltip();

  void OnMouseDown(D2D1_POINT_2F view, bool right);
  void OnMouseMove(D2D1_POINT_2F view);
  void OnMouseUp(D2D1_POINT_2F view);
  void OnKey(WPARAM key);
  void OnChar(wchar_t ch);
  // 값으로 받는다. 도구를 바꾸면 툴바를 다시 짜는데, 참조로 받으면 그 순간
  // buttons_가 갈아엎어져 이 참조가 허공을 가리킨다.
  void OnToolbarClick(Button button);

  void SetTool(Tool tool);
  // 되돌리기/다시하기 뒤처리. 크롭이나 회전이 되돌려졌으면 뷰를 다시 맞춘다.
  void AfterHistoryChange(uint32_t prev_w, uint32_t prev_h);
  void CommitText();
  void DeleteSelected();
  void DoCopy();
  void DoSave();
  void DoSaveAs();
  // 1~99 팝업. shape_index가 -1이면 다음에 찍을 번호를, 아니면 그 주석의 번호를 바꾼다.
  void ShowNumberMenu(int shape_index);

  // --- 자유선 다듬기 슬라이더 ---
  // 커서 x가 가리키는 값(0~100)으로 맞춘다. 고른 자유선이 있으면 거기에도 바로
  // 먹여 끌면서 결과를 본다.
  void DragSmoothing(const Button& button, float x);
  void DragThickness(const Button& button, float x);
  void DragAlpha(const Button& button, float x);
  void SetThickness(float value);
  void SetAlpha(int value);
  void SetColorValue(const D2D1_COLOR_F& color, bool remember);
  // `slot`이 0 이상이면 그 견본 칸을 고쳐 쓴다.
  void OpenColorPicker(int slot, POINT anchor);
  void SendPrefs();
  bool InPalette(const D2D1_COLOR_F& color) const;
  void LoadStyleFromSettings();
  // 슬라이더를 놓았을 때. 끌면서 쌓인 임시 변경을 Undo 한 칸으로 마무리한다.
  void EndSmoothingDrag();
  // 고른 주석이 펜·형광펜이면 그 번호, 아니면 -1.
  int SelectedStroke() const;
  void RequestClose();
  bool ConfirmDiscard();
  // 탭이 비었음을 호스트에 알린다 (idle_).
  void NotifyEmpty();

  Shape MakeShape(D2D1_POINT_2F start) const;
  int ButtonAt(D2D1_POINT_2F view) const;
  float Scale() const;  // DPI 배율

  HWND hwnd_ = nullptr;
  HINSTANCE instance_ = nullptr;
  D3DContext* d3d_ = nullptr;
  DeliverFn deliver_;
  PrefsFn prefs_;
  IdleFn idle_;

  WindowRenderer renderer_;
  Canvas canvas_;
  Settings settings_;

  std::vector<std::unique_ptr<Tab>> tabs_;
  int active_tab_ = -1;
  // 탭 이름에 붙일 번호. 탭을 닫아도 되돌리지 않는다 — 같은 이름이 두 번
  // 나오면 어느 쪽이 어느 것인지 알 수 없다.
  int next_tab_number_ = 1;
  // 열린 탭이 하나도 없을 때 Doc()이 돌려줄 것.
  Document empty_document_;

  std::vector<Rect> tab_rects_;
  std::vector<Rect> tab_close_rects_;
  int hover_tab_ = -1;
  bool hover_tab_close_ = false;

  std::vector<Button> buttons_;
  Tool tool_ = Tool::Rectangle;
  // 견본 여덟 칸. 칸마다 오른쪽 클릭으로 바꿀 수 있어 고정이 아니다.
  std::vector<D2D1_COLOR_F> palette_;
  // 지금 고른 색. 견본 칸 중 하나일 수도, 선택기에서 직접 고른 색일 수도
  // 있으므로 번호가 아니라 색 자체를 들고 있는다. 알파도 여기 들어 있다.
  D2D1_COLOR_F color_{1.0f, 0.231f, 0.188f, 1.0f};
  std::vector<D2D1_COLOR_F> recent_colors_;
  // 선 굵기(px). 1~48을 연속으로 쓴다.
  float thickness_ = 4.0f;
  // 설정에서 한 번만 읽어 온다 (다듬기와 같은 방식).
  bool style_loaded_ = false;
  // 바꾼 값이 쌓여 있으면 참. 호스트로 돌려보낼 때 지운다.
  bool prefs_dirty_ = false;

  bool dragging_ = false;
  bool panning_ = false;
  bool has_preview_ = false;
  Shape preview_{};
  D2D1_POINT_2F drag_start_{};
  D2D1_POINT_2F last_view_{};

  int selected_ = -1;
  int moving_ = -1;
  int resizing_ = -1;  // 끌고 있는 크기 조절 핸들 번호
  D2D1_POINT_2F move_last_{};

  int text_index_ = -1;  // 글자 입력 중인 주석
  bool crop_dragging_ = false;
  Rect crop_preview_{};

  int hover_button_ = -1;
  // 툴팁은 잠깐 머문 뒤에 뜬다. 지나가기만 할 때 줄줄이 뜨면 방해만 된다.
  bool tooltip_visible_ = false;
  bool tracking_leave_ = false;

  // 다음에 찍을 번호. 사용자가 직접 정할 수 있으므로 문서에서 매번 계산하지 않는다.
  int next_number_ = 1;

  // --- 자유선 다듬기 ---
  // 0~100. 앞으로 그릴 펜·형광펜에 먹는 값이다. 첫 캡처 때 설정에서 가져오고
  // 그 뒤로는 에디터가 들고 있는다 — 캡처마다 설정값으로 되돌아가면 방금
  // 맞춰 놓은 손맛이 매번 날아간다.
  int smoothing_ = 35;
  bool smoothing_loaded_ = false;
  // 끌고 있는 슬라이더의 버튼 번호. 없으면 -1.
  int slider_drag_ = -1;
  // 끌면서 고른 주석을 고치는 중인지 (Undo 묶음을 열어 두었는지).
  bool slider_live_ = false;

  std::wstring status_;
};

}  // namespace qc

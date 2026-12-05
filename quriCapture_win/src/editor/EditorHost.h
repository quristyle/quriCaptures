#pragma once

#include <windows.h>

#include <string>
#include <thread>

#include "app/Settings.h"
#include "capture/D3DContext.h"
#include "editor/EditorWindow.h"
#include "io/SaveQueue.h"
#include "ipc/PipeServer.h"

namespace qc {

// ---------------------------------------------------------------------------
// 편집 프로세스(quriEditor.exe)의 몸통.
//
// 캡처 프로세스가 명명 파이프로 넘겨 준 이미지를 받아 편집 창의 새 탭으로
// 연다. 받은 뒤로는 캡처 쪽과 아무 관계도 없다 — 클립보드 복사도 파일 저장도
// 자기가 한다. 캡처 프로세스가 사라져도 편집하던 그림을 끝까지 저장할 수
// 있어야 하므로, 저장 경로에 저쪽을 끼워 넣지 않는 것이 이 설계의 핵심이다.
//
// 설정은 캡처 쪽과 같은 config.json을 읽는다(exe가 같은 폴더에 있으므로
// Settings::ConfigPath()가 같은 파일을 가리킨다). 쓰는 쪽은 캡처 프로세스
// 하나로 두고, 편집 창에서 바꾼 값은 파이프로 넘긴다 — 두 프로세스가 같은
// 파일을 번갈아 덮어쓰면 나중에 저장한 쪽이 상대의 변경을 지운다.
//
// 열린 탭이 하나도 남지 않으면 프로세스를 접는다. 빈 창을 띄워 둔 채로 D3D
// 디바이스와 스왑체인을 들고 있을 이유가 없다 (성능예산 6.2).
// ---------------------------------------------------------------------------
class EditorHost {
 public:
  int Run(HINSTANCE instance);

 private:
  static LRESULT CALLBACK StaticWndProc(HWND hwnd, UINT message, WPARAM wparam, LPARAM lparam);
  LRESULT HandleMessage(UINT message, WPARAM wparam, LPARAM lparam);

  bool CreateHostWindow(HINSTANCE instance);
  // D3D 초기화는 프로세스가 뜨자마자 백그라운드에서 시작한다. 첫 이미지가
  // 파이프로 넘어오는 동안 겹쳐 돌리려는 것이다. 여기서 끝났는지 확인하고,
  // 아직이면 기다린다.
  bool EnsureD3D();

  void OnOpenImage(CpuImage& image, const std::wstring& what);
  // 편집 결과를 실제로 내보낸다. 복사는 즉시, 저장은 워커로 넘긴다.
  void DeliverImage(CpuImage image, bool clipboard, bool file,
                    const std::wstring& explicit_path);
  void OnPrefs(const EditorWindow::Prefs& prefs);

  HWND hwnd_ = nullptr;
  HINSTANCE instance_ = nullptr;

  Settings settings_;
  D3DContext d3d_;
  std::thread d3d_thread_;
  bool d3d_ok_ = false;
  bool d3d_bound_ = false;

  EditorWindow editor_;
  SaveQueue saves_;
  PipeServer server_;

  // 마지막 탭이 닫혀 종료가 예약됐는지. 종료 직전에 이미지가 하나 더 들어오면
  // 취소한다 — 닫는 순간과 새 캡처가 겹치는 일은 생각보다 자주 일어난다.
  bool quitting_ = false;
};

}  // namespace qc

#pragma once

#include <windows.h>

#include <string>

#include "capture/CaptureTypes.h"

namespace qc {

// ---------------------------------------------------------------------------
// 편집 프로세스(quriEditor.exe)로 가는 통로.
//
// 편집 창을 같은 프로세스에 두지 않는 이유는 하나다. 캡처 쪽은 전역 키보드
// 후크·DXGI 중복화·WinRT 캡처처럼 드라이버와 OS 깊숙한 곳을 건드리는 코드를
// 들고 있어서, 여기서 한 번 넘어지면 프로세스가 통째로 사라진다. 그때 편집
// 중이던 그림까지 같이 사라지면 안 된다.
//
// 그래서 편집 창은 따로 띄운 프로세스가 들고 있고, 캡처 쪽은 그 프로세스에
// 이미지를 "넘겨주기만" 한다. 넘긴 뒤로는 아무 관계도 없다 —
//   · 자식 프로세스 핸들을 바로 닫는다 (부모-자식 관계를 남기지 않는다)
//   · 핸들을 물려주지 않는다 (bInheritHandles = FALSE)
//   · 작업 개체(Job)에 묶여 있으면 빠져나온다 (CREATE_BREAKAWAY_FROM_JOB)
// 캡처 프로세스를 작업 관리자에서 강제 종료해도 편집 창은 그대로 남는다.
// ---------------------------------------------------------------------------
class EditorClient {
 public:
  // exe 경로를 미리 풀어 둔다. 실패해도 Open에서 다시 시도한다.
  // (instance는 쓰지 않는다 — 경로는 늘 실행 파일 자신에서 푼다)
  void Attach(HINSTANCE instance);

  // 이미지를 편집 프로세스로 넘긴다. 떠 있지 않으면 먼저 띄운다.
  //
  // 저쪽이 다 받은 뒤에 돌아온다. false면 캡처는 아직 호출자 손에 있으므로
  // 평소 경로(클립보드/파일)로 내보내면 된다 — 캡처를 잃지 않는다.
  bool Open(const CpuImage& image, const std::wstring& what);

  // 편집 프로세스가 살아 있는지. 뮤텍스로 본다 — 파이프가 아직 서기 전이나
  // 한 건을 받고 다음을 기다리는 찰나에도 정확하다.
  bool IsRunning() const;

 private:
  bool Launch();
  // 파이프가 설 때까지 기다린다. 아직 떠 있지 않으면 그 사이에 띄운다.
  // launched는 이미 한 번 띄웠는지 — 같은 전송에서 두 번 띄우지 않기 위한 것.
  bool WaitForEditor(const std::wstring& pipe, bool& launched);

  std::wstring exe_path_;
};

}  // namespace qc

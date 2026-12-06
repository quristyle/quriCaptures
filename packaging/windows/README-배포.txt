quriCapture (Windows 10/11 x64)

quriCapture.exe 를 실행하면 트레이 아이콘으로 들어갑니다.
Win+Shift+S / F / A / D 로 영역 · 모니터 · 창 · 직전 영역을 캡처합니다.

네 실행 파일은 반드시 같은 폴더에 두세요. 서로를 자기 옆에서 찾습니다.
빠져 있으면 그 기능만 조용히 동작하지 않습니다 — quriEditor 가 없으면
편집 모드 대신 클립보드 · 파일로 가고, quriWatchdog 이 없으면 자동 복구와
자동 실행 등록이 캡처 본체로 되돌아갑니다.

정적 CRT 로 링크했으므로 Visual C++ 재배포 패키지는 필요 없습니다.

로그인할 때 자동 실행은 트레이 메뉴의 [설정…] 에서 켭니다.
설치만으로 켜지 않는 것은, 전역 단축키를 말없이 가져가지 않기 위해서입니다.

Win+Shift+S 는 윈도우의 기본 캡처 도구가 쥐고 있는 조합입니다. 기본
설정에서 [윈도우가 쓰는 단축키도 가로채기] 가 켜져 있어 그대로 동작하고,
끄면 이 하나만 안 먹습니다. 나머지 셋은 비어 있는 조합이라 가로채기 없이
등록됩니다.

무엇이 안 될 때는 qc-capture-test.exe --doctor 를 터미널에서 실행하면
화면 읽기 · 프로세스 · 자동 실행을 한 번에 확인해 줍니다.

설정   exe 옆에 config.json 이 있으면 그것(포터블),
       없으면 %APPDATA%\quriCapture\config.json
로그   %LOCALAPPDATA%\quriCapture\quriCapture.log
저장   %USERPROFILE%\Pictures\quriCapture\

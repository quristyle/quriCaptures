cmake_minimum_required(VERSION 3.21)

# 정적 CRT(/MT) 선택을 위해 CMP0091 NEW 필요
cmake_policy(SET CMP0091 NEW)

project(quriCapture
    VERSION 0.1.0
    DESCRIPTION "Lightweight hardware-accelerated screen capture for Windows"
    LANGUAGES CXX)

if(NOT WIN32)
    message(FATAL_ERROR "quriCapture는 Windows 전용입니다.")
endif()
if(NOT MSVC)
    message(FATAL_ERROR "MSVC 툴셋이 필요합니다 (C++/WinRT, DirectX 연동).")
endif()

set(CMAKE_CXX_STANDARD 20)
set(CMAKE_CXX_STANDARD_REQUIRED ON)
set(CMAKE_CXX_EXTENSIONS OFF)

# 런타임 DLL 의존성 제거 → 단일 exe 배포 (성능예산 6.2: 런타임 의존성 0개)
set(CMAKE_MSVC_RUNTIME_LIBRARY "MultiThreaded$<$<CONFIG:Debug>:Debug>")

# ---------------------------------------------------------------------------
# Windows SDK의 C++/WinRT 헤더 경로 탐색
#   VS 생성기는 기본 IncludePath에 cppwinrt를 포함하지만, Ninja 등 다른
#   생성기에서도 동작하도록 명시적으로 찾아 둔다.
# ---------------------------------------------------------------------------
set(QC_CPPWINRT_INCLUDE "")
set(_qc_sdk_root "$ENV{ProgramFiles\(x86\)}/Windows Kits/10")
if(EXISTS "${_qc_sdk_root}/Include")
    file(GLOB _qc_sdk_versions RELATIVE "${_qc_sdk_root}/Include" "${_qc_sdk_root}/Include/10.*")
    if(_qc_sdk_versions)
        list(SORT _qc_sdk_versions)
        list(REVERSE _qc_sdk_versions)
        list(GET _qc_sdk_versions 0 _qc_sdk_ver)
        set(_qc_candidate "${_qc_sdk_root}/Include/${_qc_sdk_ver}/cppwinrt")
        if(EXISTS "${_qc_candidate}/winrt/base.h")
            set(QC_CPPWINRT_INCLUDE "${_qc_candidate}")
            message(STATUS "C++/WinRT 헤더: ${QC_CPPWINRT_INCLUDE}")
        endif()
    endif()
endif()
if(NOT QC_CPPWINRT_INCLUDE)
    message(WARNING "C++/WinRT 헤더를 못 찾았습니다. 기본 INCLUDE 경로에 의존합니다.")
endif()

# ---------------------------------------------------------------------------
# 공통 컴파일/링크 옵션
# ---------------------------------------------------------------------------
add_library(qc_options INTERFACE)
target_compile_options(qc_options INTERFACE
    /utf-8              # 소스가 UTF-8 (한글 주석/문자열)
    /W4                 # 경고 수준
    /permissive-        # 표준 준수
    /EHsc               # C++/WinRT는 예외 필요
    /Zc:__cplusplus
    /Zc:preprocessor
    /MP                 # 병렬 컴파일
    $<$<CONFIG:Release>:/O2>
    $<$<CONFIG:Release>:/Oi>
    $<$<CONFIG:Release>:/Gy>   # 함수 단위 링크 → /OPT:ICF 효과
    $<$<CONFIG:Release>:/Gw>   # 전역 데이터 최적화
    $<$<CONFIG:Release>:/GL>   # 전체 프로그램 최적화
    $<$<CONFIG:Release>:/GS->  # 버퍼 보안 검사 해제(성능)
)
target_compile_definitions(qc_options INTERFACE
    UNICODE _UNICODE
    WIN32_LEAN_AND_MEAN
    NOMINMAX
    NOSERVICE NOMCX NOIME
    _CRT_SECURE_NO_WARNINGS
    WINRT_LEAN_AND_MEAN
    $<$<CONFIG:Release>:NDEBUG>
)
target_link_options(qc_options INTERFACE
    $<$<CONFIG:Release>:/LTCG>
    $<$<CONFIG:Release>:/OPT:REF>
    $<$<CONFIG:Release>:/OPT:ICF>
)

# ---------------------------------------------------------------------------
# qc_core : 두 exe가 함께 쓰는 정적 라이브러리
#
# 캡처 본체(quriCapture)와 편집 창(quriEditor)은 프로세스가 다르지만 코드는
# 상당 부분을 공유한다 — D3D 디바이스, 이미지 인코딩, 설정 파일, 창 렌더러,
# 그리고 둘을 잇는 IPC. 여기 모아 두고 양쪽에서 링크한다.
# ---------------------------------------------------------------------------
add_library(qc_core STATIC
    src/common/Logger.cpp
    src/common/StringUtil.cpp
    # 색 글자("#RRGGBB")와 HSV 변환. 설정과 색 선택기가 같이 쓴다.
    src/common/Color.cpp
    src/capture/D3DContext.cpp
    src/capture/MonitorEnum.cpp
    src/capture/WindowDetector.cpp
    src/capture/WgcBackend.cpp
    src/capture/DxgiDuplBackend.cpp
    src/capture/GdiBackend.cpp
    src/capture/CaptureService.cpp
    src/io/ImageEncoder.cpp
    src/io/FileNamer.cpp
    src/io/ClipboardWriter.cpp
    src/io/SaveQueue.cpp
    # 프로세스 사이 전문(명명 파이프)
    src/ipc/IpcProtocol.cpp
    src/ipc/PipeServer.cpp
    src/ipc/PipeClient.cpp
    # 두 exe가 같은 config.json을 읽고, 같은 아이콘을 쓰고, 같은 렌더러로 그린다.
    # (편집 창은 HotkeyManager의 FormatHotkey만 쓴다 — 툴팁에 단축키를 적는 데)
    src/app/Settings.cpp
    src/app/AppIcon.cpp
    src/app/HotkeyManager.cpp
    src/render/WindowRenderer.cpp
    # 세 프로세스가 서로를 찾고 띄우는 데 쓰는 이름과 기동 코드
    src/app/Watchdog.cpp
)
target_include_directories(qc_core PUBLIC src)
if(QC_CPPWINRT_INCLUDE)
    target_include_directories(qc_core PUBLIC "${QC_CPPWINRT_INCLUDE}")
endif()
target_link_libraries(qc_core PUBLIC
    qc_options
    d3d11 dxgi dxguid
    d2d1              # 오버레이/에디터 렌더링 (WindowRenderer)
    dwrite            # 텍스트
    windowsapp        # WinRT ABI (C++/WinRT)
    windowscodecs     # WIC 이미지 인코딩
    shcore            # Per-Monitor DPI
    dwmapi            # 창 실제 경계(DWMWA_EXTENDED_FRAME_BOUNDS)
    user32 gdi32 ole32 shell32
    psapi             # 성능예산 자가 측정(private 커밋)
)

# ---------------------------------------------------------------------------
# qc_capture_test : M1 검증용 콘솔 도구
# ---------------------------------------------------------------------------
# 매니페스트는 .rc 리소스로 직접 임베드한다 (링커 자동 생성은 끈다).
add_executable(qc_capture_test
    src/tools/capture_test_main.cpp
    res/app.rc)
target_link_libraries(qc_capture_test PRIVATE qc_core)
set_target_properties(qc_capture_test PROPERTIES LINK_FLAGS "/MANIFEST:NO")

# ---------------------------------------------------------------------------
# quriCapture : 트레이 상주 본체 (M2)
#
# 캡처·단축키·오버레이·핀·히스토리·설정까지. 편집 창은 들어 있지 않다 —
# 여기서 넘어지면 프로세스가 통째로 사라지는데, 그때 편집 중이던 그림까지
# 같이 잃지 않으려고 따로 떼어 냈다 (src/app/EditorClient.h 참고).
# ---------------------------------------------------------------------------
add_executable(quriCapture WIN32
    src/main.cpp
    src/app/App.cpp
    src/app/AutoStart.cpp
    src/app/SettingsWindow.cpp
    src/app/TrayIcon.cpp
    src/app/EditorClient.cpp
    src/overlay/SelectionOverlay.cpp
    src/pin/PinWindow.cpp
    src/history/HistoryStore.cpp
    src/history/HistoryWindow.cpp
    res/app.rc
)
target_link_libraries(quriCapture PRIVATE qc_core)
set_target_properties(quriCapture PROPERTIES LINK_FLAGS "/MANIFEST:NO")

# ---------------------------------------------------------------------------
# quriEditor : 편집 창 전용 프로세스 (M5)
#
# quriCapture.exe가 명명 파이프로 이미지를 넘기면 새 탭으로 연다. 받은 뒤로는
# 캡처 쪽과 아무 관계도 없다 — 클립보드 복사도 파일 저장도 자기가 한다.
# 캡처 프로세스가 죽어도 편집하던 그림을 끝까지 저장할 수 있어야 하므로,
# 저장 경로에 저쪽을 끼워 넣지 않았다.
#
# 두 exe는 반드시 같은 폴더에 있어야 한다 — 캡처 쪽이 자기 옆에서 찾는다.
# ---------------------------------------------------------------------------
add_executable(quriEditor WIN32
    src/editor_main.cpp
    src/editor/EditorHost.cpp
    src/editor/ColorPicker.cpp
    src/editor/Document.cpp
    src/editor/Canvas.cpp
    src/editor/EditorWindow.cpp
    res/app.rc
)
target_link_libraries(quriEditor PRIVATE qc_core)
set_target_properties(quriEditor PROPERTIES LINK_FLAGS "/MANIFEST:NO")

# ---------------------------------------------------------------------------
# quriWatchdog : 캡처 본체를 지키는 감시자 (M6)
#
# quriCapture.exe를 띄우고, 비정상 종료하면 잠시 뒤 다시 띄운다. 창도 트레이
# 아이콘도 없고, 기다리는 동안은 커널이 재워 두므로 CPU를 쓰지 않는다.
# Windows 시작 시 자동 실행에 등록되는 것이 이 프로그램이다.
# ---------------------------------------------------------------------------
add_executable(quriWatchdog WIN32
    src/watchdog_main.cpp
    res/app.rc
)
target_link_libraries(quriWatchdog PRIVATE qc_core)
set_target_properties(quriWatchdog PROPERTIES LINK_FLAGS "/MANIFEST:NO")

# 셋이 한 벌이다. 하나만 빌드해 두고 실행하면 편집 모드나 자동 복구가 조용히
# 빠지므로 의존을 걸어 둔다 (링크 의존은 아니다).
add_dependencies(quriCapture quriEditor quriWatchdog)

message(STATUS "quriCapture ${PROJECT_VERSION} / 런타임: ${CMAKE_MSVC_RUNTIME_LIBRARY}")

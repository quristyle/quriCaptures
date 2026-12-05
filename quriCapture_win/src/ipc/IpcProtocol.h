#pragma once

#include <cstdint>
#include <string>
#include <vector>

namespace qc {

// ---------------------------------------------------------------------------
// 캡처 프로세스 ↔ 편집 프로세스 사이의 전문(電文) 규약.
//
// 두 exe는 같은 폴더에 함께 놓이지만 한쪽만 덮어써지는 일이 생긴다(빌드 중
// 편집 창이 떠 있으면 그 exe는 잠겨서 복사가 실패한다). 그래서 매직과 버전을
// 전문 앞머리에 박아 두고 서로 확인한다. 어긋나면 조용히 무시하는 대신
// 로그를 남기고 거절한다 — 픽셀 수백 MB를 엉뚱하게 해석하는 것보다 낫다.
// ---------------------------------------------------------------------------

inline constexpr uint32_t kIpcMagic = 0x31504351;  // 'QCP1' (리틀엔디언)
inline constexpr uint32_t kIpcVersion = 1;

// 전문 하나의 payload 상한. 망가진 헤더 하나로 수 GB를 할당하지 않기 위한
// 안전장치다. 8K 모니터 두 대를 합쳐도(15360x4320 BGRA = 253MB) 들어간다.
inline constexpr uint32_t kIpcMaxPayload = 512u * 1024u * 1024u;

// 전문을 다 받아 처리한 뒤 서버가 돌려보내는 한 바이트.
//
// 이게 없으면 "저쪽이 받았다"를 알 방법이 없다. 쓰기만 하고 끊으면 커널
// 버퍼에 남은 채로 성공처럼 보이고, FlushFileBuffers로 기다리자니 서버가
// 먼저 끊어 버리면 멀쩡히 전달된 전문이 ERROR_BROKEN_PIPE로 실패가 된다 —
// 실제로 그렇게 났다. 한 바이트를 되읽으면 그 경합이 통째로 사라진다.
inline constexpr uint8_t kIpcAck = 0x06;
inline constexpr uint8_t kIpcNak = 0x15;

enum class IpcType : uint32_t {
  OpenImage = 1,     // 캡처 → 편집 : 이미지 한 장을 새 탭으로 연다
  Ping = 2,          // 캡처 → 편집 : 살아 있는지만 본다 (payload 없음)
  PrefsUpdate = 10,  // 편집 → 캡처 : 편집 창에서 바꾼 설정값
};

// payload 배치: [text_chars 개의 wchar_t][픽셀 바이트]
// 문자열에 널 종료는 넣지 않는다 — 길이를 헤더가 들고 있다.
#pragma pack(push, 4)
struct IpcHeader {
  uint32_t magic = kIpcMagic;
  uint32_t version = kIpcVersion;
  uint32_t type = 0;
  uint32_t payload_bytes = 0;

  uint32_t width = 0;
  uint32_t height = 0;
  uint32_t stride = 0;       // 바이트 단위 행 간격 (width*4보다 클 수 있다)
  uint32_t text_chars = 0;   // payload 앞머리의 wchar_t 개수

  int32_t value = 0;         // 범용 정수 (PrefsUpdate의 stroke_smoothing)
  uint32_t reserved[3] = {0, 0, 0};
};
#pragma pack(pop)

static_assert(sizeof(IpcHeader) == 48, "헤더 크기가 바뀌면 kIpcVersion을 올려야 한다");

// 받아 둔 전문 한 건.
struct IpcMessage {
  IpcHeader header{};
  std::vector<uint8_t> payload;

  IpcType Type() const { return static_cast<IpcType>(header.type); }

  // payload 앞머리의 문자열.
  std::wstring Text() const;
  // 문자열 뒤의 픽셀. 없으면 nullptr.
  const uint8_t* Pixels() const;
  size_t PixelBytes() const;
};

// ---------------------------------------------------------------------------
// 파이프 이름은 로그온 세션마다 다르다. 원격 데스크톱으로 두 사람이 같은 PC에
// 동시에 들어와 있어도 서로의 편집 창으로 캡처가 넘어가지 않는다.
// ---------------------------------------------------------------------------
std::wstring EditorPipeName();  // 편집 프로세스가 연다 (캡처가 접속한다)
std::wstring AppPipeName();     // 캡처 프로세스가 연다 (편집이 접속한다)

// 편집 프로세스가 살아 있는지 알려 주는 뮤텍스 이름. 파이프가 아직 안 섰거나
// 방금 한 건을 받고 다음 인스턴스를 만드는 찰나에도 "떠 있다"를 정확히 알려면
// 파이프 존재 여부만으로는 모자란다.
std::wstring EditorInstanceMutexName();

}  // namespace qc

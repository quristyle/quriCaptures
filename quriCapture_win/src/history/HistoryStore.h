#pragma once

#include <windows.h>

#include <cstdint>
#include <string>
#include <vector>

#include "capture/CaptureTypes.h"

namespace qc {

// 히스토리에 남는 캡처 한 건.
struct HistoryEntry {
  std::wstring path;      // 전체 이미지가 있는 파일
  bool owned = false;     // 우리가 캐시에 쓴 것 — 지워도 되는 파일
  uint32_t width = 0;
  uint32_t height = 0;
  SYSTEMTIME time{};
  CpuImage thumb;         // 목록에 그릴 작은 그림
};

// ---------------------------------------------------------------------------
// 최근 캡처 보관함.
//
// 전체 이미지를 메모리에 쌓지 않는다. 한 장이 수십 MB라 열 장만 들어도 상주
// 예산(6.2)이 무너진다. 그래서 메모리에는 썸네일만 두고, 원본은 파일로 둔다.
//   - 파일로 저장하는 설정이면 그 파일을 그대로 가리킨다 (중복 없음).
//   - 저장하지 않는 설정이면 캐시 폴더에 PNG로 한 벌 써 둔다.
// 캐시 쓰기는 느린 인코딩이므로 호출자가 SaveQueue로 넘긴다 (6.3-③).
// PendingCachePath()가 비어 있지 않으면 그 경로로 써 달라는 뜻이다.
//
// 이 보관함은 "이번 실행 동안"만 유지된다. 시작할 때 남아 있던 캐시 파일은
// 지운다. 재시작 뒤에도 보이게 하려면 색인 파일과 썸네일 복원이 필요한데,
// 그 비용(시작 300ms 예산)을 쓸 만한 기능인지 아직 확인되지 않았다.
// ---------------------------------------------------------------------------
class HistoryStore {
 public:
  void Initialize(size_t max_entries);
  void Shutdown();  // 캐시 파일을 치운다

  // 항목을 추가한다. existing_path가 비어 있으면 캐시 경로를 새로 만들어
  // 돌려준다 — 호출자가 그 경로로 저장을 걸어야 한다. 비어 있지 않게
  // 돌아온 경로가 아직 디스크에 없을 수 있다는 뜻이기도 하다.
  std::wstring Add(const CpuImage& image, const std::wstring& existing_path);

  const std::vector<HistoryEntry>& Entries() const { return entries_; }
  size_t Count() const { return entries_.size(); }

  // 전체 이미지를 파일에서 읽어 온다.
  bool Load(size_t index, CpuImage& out) const;

  void Remove(size_t index);
  void Clear();

  // 우리가 쓴 캐시 파일인지. 저장 완료 알림을 띄울지 말지 가르는 데 쓴다.
  bool IsCachePath(const std::wstring& path) const;

  size_t ThumbBytes() const;

 private:
  void DeleteCacheFile(const HistoryEntry& entry);

  std::vector<HistoryEntry> entries_;  // 앞이 최신
  std::wstring cache_dir_;
  size_t max_entries_ = 20;
  uint32_t serial_ = 0;
};

// 긴 변이 max_edge를 넘지 않도록 줄인 사본. 블록 평균이라 축소해도 깨끗하다.
CpuImage MakeThumbnail(const CpuImage& image, uint32_t max_edge);

}  // namespace qc

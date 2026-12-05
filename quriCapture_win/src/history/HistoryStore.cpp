#include "history/HistoryStore.h"

#include <shlobj.h>

#include <algorithm>
#include <format>

#include "common/Logger.h"
#include "io/ImageEncoder.h"

namespace qc {
namespace {

constexpr uint32_t kThumbEdge = 160;
constexpr wchar_t kCachePrefix[] = L"qc_hist_";

std::wstring LocalAppDataDir() {
  wchar_t* path = nullptr;
  if (FAILED(SHGetKnownFolderPath(FOLDERID_LocalAppData, 0, nullptr, &path)) || path == nullptr) {
    return std::wstring();
  }
  std::wstring result(path);
  CoTaskMemFree(path);
  return result;
}

}  // namespace

CpuImage MakeThumbnail(const CpuImage& image, uint32_t max_edge) {
  CpuImage thumb;
  if (!image.IsValid() || max_edge == 0) {
    return thumb;
  }

  // 정수 배수로만 줄인다. 1/n 블록 평균이면 나눗셈 없이 합만으로 끝나고,
  // 썸네일 품질에는 충분하다.
  const uint32_t longest = (std::max)(image.width, image.height);
  uint32_t step = (longest + max_edge - 1) / max_edge;
  step = (std::max)(step, 1u);

  thumb.width = (std::max)(1u, image.width / step);
  thumb.height = (std::max)(1u, image.height / step);
  thumb.stride = thumb.width * 4;
  thumb.pixels.resize(static_cast<size_t>(thumb.stride) * thumb.height);

  const uint32_t samples = step * step;
  for (uint32_t y = 0; y < thumb.height; ++y) {
    uint8_t* dst = thumb.pixels.data() + static_cast<size_t>(y) * thumb.stride;
    for (uint32_t x = 0; x < thumb.width; ++x) {
      uint32_t sum[4] = {0, 0, 0, 0};
      for (uint32_t sy = 0; sy < step; ++sy) {
        const uint32_t src_y = (std::min)(y * step + sy, image.height - 1);
        const uint8_t* row = image.pixels.data() + static_cast<size_t>(src_y) * image.stride;
        for (uint32_t sx = 0; sx < step; ++sx) {
          const uint32_t src_x = (std::min)(x * step + sx, image.width - 1);
          const uint8_t* px = row + static_cast<size_t>(src_x) * 4;
          sum[0] += px[0];
          sum[1] += px[1];
          sum[2] += px[2];
          sum[3] += px[3];
        }
      }
      dst[x * 4 + 0] = static_cast<uint8_t>(sum[0] / samples);
      dst[x * 4 + 1] = static_cast<uint8_t>(sum[1] / samples);
      dst[x * 4 + 2] = static_cast<uint8_t>(sum[2] / samples);
      dst[x * 4 + 3] = 255;
    }
  }
  return thumb;
}

void HistoryStore::Initialize(size_t max_entries) {
  max_entries_ = max_entries > 0 ? max_entries : 1;

  const std::wstring base = LocalAppDataDir();
  if (base.empty()) {
    QC_WARN(L"LocalAppData를 찾지 못해 히스토리 캐시를 끕니다");
    return;
  }
  cache_dir_ = base + L"\\quriCapture\\history";
  SHCreateDirectoryExW(nullptr, cache_dir_.c_str(), nullptr);

  // 지난 실행에서 남은 캐시 파일을 치운다. 이 보관함은 실행 단위라
  // 남겨 두면 디스크만 먹는다.
  WIN32_FIND_DATAW find{};
  const std::wstring pattern = cache_dir_ + L"\\" + kCachePrefix + L"*.png";
  HANDLE handle = FindFirstFileW(pattern.c_str(), &find);
  if (handle != INVALID_HANDLE_VALUE) {
    int removed = 0;
    do {
      DeleteFileW((cache_dir_ + L"\\" + find.cFileName).c_str());
      ++removed;
    } while (FindNextFileW(handle, &find));
    FindClose(handle);
    if (removed > 0) {
      QC_INFO(L"히스토리 캐시 정리 — {}개", removed);
    }
  }
}

void HistoryStore::Shutdown() {
  Clear();
}

std::wstring HistoryStore::Add(const CpuImage& image, const std::wstring& existing_path) {
  if (!image.IsValid()) {
    return std::wstring();
  }

  HistoryEntry entry;
  entry.width = image.width;
  entry.height = image.height;
  GetLocalTime(&entry.time);
  entry.thumb = MakeThumbnail(image, kThumbEdge);

  std::wstring to_write;
  if (!existing_path.empty()) {
    entry.path = existing_path;
    entry.owned = false;
  } else if (!cache_dir_.empty()) {
    entry.path = std::format(L"{}\\{}{:04}_{:02}{:02}{:02}.png", cache_dir_, kCachePrefix,
                             ++serial_, entry.time.wHour, entry.time.wMinute, entry.time.wSecond);
    entry.owned = true;
    to_write = entry.path;
  }
  // 캐시가 꺼져 있으면 경로 없는 항목이 된다 — 썸네일은 보이고 꺼내기만 안 된다.

  entries_.insert(entries_.begin(), std::move(entry));
  while (entries_.size() > max_entries_) {
    DeleteCacheFile(entries_.back());
    entries_.pop_back();
  }
  return to_write;
}

bool HistoryStore::Load(size_t index, CpuImage& out) const {
  if (index >= entries_.size() || entries_[index].path.empty()) {
    return false;
  }
  return LoadImageFile(entries_[index].path, out);
}

void HistoryStore::Remove(size_t index) {
  if (index >= entries_.size()) {
    return;
  }
  DeleteCacheFile(entries_[index]);
  entries_.erase(entries_.begin() + static_cast<ptrdiff_t>(index));
}

void HistoryStore::Clear() {
  for (const auto& entry : entries_) {
    DeleteCacheFile(entry);
  }
  entries_.clear();
}

bool HistoryStore::IsCachePath(const std::wstring& path) const {
  return !cache_dir_.empty() && path.compare(0, cache_dir_.size(), cache_dir_) == 0;
}

size_t HistoryStore::ThumbBytes() const {
  size_t total = 0;
  for (const auto& entry : entries_) {
    total += entry.thumb.pixels.size();
  }
  return total;
}

void HistoryStore::DeleteCacheFile(const HistoryEntry& entry) {
  // 사용자가 직접 저장한 파일은 절대 건드리지 않는다. 우리가 쓴 것만 지운다.
  if (entry.owned && !entry.path.empty()) {
    DeleteFileW(entry.path.c_str());
  }
}

}  // namespace qc

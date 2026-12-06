//! Windows 리소스(매니페스트·아이콘)를 심는다. 다른 OS 에서는 아무 일도
//! 하지 않는다. 자세한 사정은 `qc-winres` 머리말에 있다.

fn main() {
    qc_winres::embed();
}

#include "flutter_window.h"

#include <algorithm>
#include <optional>

#include "flutter/generated_plugin_registrant.h"

namespace {

constexpr wchar_t kSettingsKey[] = L"Software\\Conduit\\Windows";
constexpr wchar_t kPlacementValue[] = L"WindowPlacement";

}  // namespace

void FlutterWindow::RestorePlacement() {
  HWND window = GetHandle();
  WINDOWPLACEMENT placement = {sizeof(WINDOWPLACEMENT)};
  if (!::GetWindowPlacement(window, &placement)) return;
  RECT saved = {};
  DWORD size = sizeof(saved);
  const bool known =
      ::RegGetValueW(HKEY_CURRENT_USER, kSettingsKey, kPlacementValue,
                     RRF_RT_REG_BINARY, nullptr, &saved,
                     &size) == ERROR_SUCCESS &&
      size == sizeof(saved) && saved.right - saved.left >= 200 &&
      saved.bottom - saved.top >= 200 &&
      ::MonitorFromRect(&saved, MONITOR_DEFAULTTONULL) != nullptr;
  if (!known) {
    MONITORINFO monitor = {sizeof(MONITORINFO)};
    HMONITOR on = ::MonitorFromWindow(window, MONITOR_DEFAULTTOPRIMARY);
    if (!::GetMonitorInfoW(on, &monitor)) return;
    const RECT &work = monitor.rcWork;
    const double scale = ::GetDpiForWindow(window) / 96.0;
    const LONG width =
        (std::min)(static_cast<LONG>(1180 * scale), work.right - work.left);
    const LONG height =
        (std::min)(static_cast<LONG>(780 * scale), work.bottom - work.top);
    // Placements count from the work area's corner.
    saved.left = monitor.rcMonitor.left + (work.right - work.left - width) / 2;
    saved.top = monitor.rcMonitor.top + (work.bottom - work.top - height) / 2;
    saved.right = saved.left + width;
    saved.bottom = saved.top + height;
  }
  placement.rcNormalPosition = saved;
  placement.showCmd = SW_HIDE;
  // Twice: on a monitor with another scale the first one changes the size.
  ::SetWindowPlacement(window, &placement);
  ::SetWindowPlacement(window, &placement);
  remember_placement_ = true;
}

FlutterWindow::FlutterWindow(const flutter::DartProject& project)
    : project_(project) {}

FlutterWindow::~FlutterWindow() {}

bool FlutterWindow::OnCreate() {
  if (!Win32Window::OnCreate()) {
    return false;
  }

  RECT frame = GetClientArea();

  // The size here must match the window dimensions to avoid unnecessary surface
  // creation / destruction in the startup path.
  flutter_controller_ = std::make_unique<flutter::FlutterViewController>(
      frame.right - frame.left, frame.bottom - frame.top, project_);
  // Ensure that basic setup of the controller was successful.
  if (!flutter_controller_->engine() || !flutter_controller_->view()) {
    return false;
  }
  RegisterPlugins(flutter_controller_->engine());
  SetChildContent(flutter_controller_->view()->GetNativeWindow());

  // Dart shows each window itself (window_manager) once it is sized and placed, so the
  // toast host never flashes a full-size window.

  // Flutter can complete the first frame before the "show window" callback is
  // registered. The following call ensures a frame is pending to ensure the
  // window is shown. It is a no-op if the first frame hasn't completed yet.
  flutter_controller_->ForceRedraw();

  return true;
}

void FlutterWindow::OnDestroy() {
  if (flutter_controller_) {
    flutter_controller_ = nullptr;
  }

  Win32Window::OnDestroy();
}

LRESULT
FlutterWindow::MessageHandler(HWND hwnd, UINT const message,
                              WPARAM const wparam,
                              LPARAM const lparam) noexcept {
  // Before the plugins, which may keep the message to themselves.
  if (message == WM_EXITSIZEMOVE && remember_placement_) {
    WINDOWPLACEMENT placement = {sizeof(WINDOWPLACEMENT)};
    if (::GetWindowPlacement(hwnd, &placement)) {
      ::RegSetKeyValueW(HKEY_CURRENT_USER, kSettingsKey, kPlacementValue,
                        REG_BINARY, &placement.rcNormalPosition,
                        sizeof(placement.rcNormalPosition));
    }
  }

  // Give Flutter, including plugins, an opportunity to handle window messages.
  if (flutter_controller_) {
    std::optional<LRESULT> result =
        flutter_controller_->HandleTopLevelWindowProc(hwnd, message, wparam,
                                                      lparam);
    if (result) {
      return *result;
    }
  }

  switch (message) {
    case WM_FONTCHANGE:
      flutter_controller_->engine()->ReloadSystemFonts();
      break;
  }

  return Win32Window::MessageHandler(hwnd, message, wparam, lparam);
}

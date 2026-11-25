#include "web_panel.h"

#include <WebView2.h>
#include <shlobj.h>
#include <wrl.h>

#include <filesystem>
#include <string_view>

#include "utils.h"

namespace {
using flutter::EncodableList;
using flutter::EncodableMap;
using flutter::EncodableValue;
using Microsoft::WRL::Callback;
using Microsoft::WRL::ComPtr;

constexpr wchar_t kHost[] = L"dolores-panel.invalid";
constexpr wchar_t kOrigin[] = L"https://dolores-panel.invalid/";
constexpr wchar_t kPage[] = L"https://dolores-panel.invalid/index.html";
constexpr size_t kMessageUnits = 128 * 1024;

std::filesystem::path AssetFolder() {
  wchar_t program[32768];
  const DWORD length = GetModuleFileNameW(nullptr, program, ARRAYSIZE(program));
  if (!length || length == ARRAYSIZE(program)) return {};
  return std::filesystem::path(program).parent_path() / L"dsh-runtime" / L"web";
}

std::filesystem::path BrowserProfile() {
  wchar_t directory[32768];
  const DWORD length =
      GetEnvironmentVariableW(L"DOLORES_DATA_DIR", directory, ARRAYSIZE(directory));
  if (length && length < ARRAYSIZE(directory)) {
    std::filesystem::path profile(directory);
    if (profile.is_absolute()) return profile / L"webview";
  }
  PWSTR known = nullptr;
  if (FAILED(SHGetKnownFolderPath(FOLDERID_LocalAppData, 0, nullptr, &known))) {
    return {};
  }
  const std::filesystem::path profile(known);
  CoTaskMemFree(known);
  return profile / L"dev.dolores.desktop" / L"webview";
}

const EncodableValue* Field(const EncodableMap& map, const char* name) {
  const auto entry = map.find(EncodableValue(name));
  return entry == map.end() ? nullptr : &entry->second;
}

std::wstring WideJson(const std::string& json) {
  if (json.empty() || json.size() > 4 * kMessageUnits) return {};
  const int size = static_cast<int>(json.size());
  const int count = MultiByteToWideChar(CP_UTF8, MB_ERR_INVALID_CHARS,
                                        json.data(), size, nullptr, 0);
  if (count <= 0 || count > static_cast<int>(kMessageUnits)) return {};
  std::wstring wide(count, L'\0');
  if (!MultiByteToWideChar(CP_UTF8, MB_ERR_INVALID_CHARS, json.data(), size,
                           wide.data(), count)) return {};
  return wide;
}
}  // namespace

struct WebPanel::Surface : std::enable_shared_from_this<Surface> {
  HWND parent;
  std::string token;
  std::function<void(const std::string&, const std::string&)> notify;
  std::filesystem::path assets;
  ComPtr<ICoreWebView2Environment> environment;
  ComPtr<ICoreWebView2Controller> controller;
  ComPtr<ICoreWebView2> view;
  RECT bounds{};
  bool started = false;
  bool healthy = true;
  bool shown = false;

  ~Surface() {
    if (controller) controller->Close();
  }

  void Fail(const std::string& message) {
    if (!healthy) return;
    healthy = false;
    if (controller) controller->put_IsVisible(FALSE);
    notify("failure", message);
  }

  void SetBounds() {
    if (!controller) return;
    controller->put_Bounds(bounds);
    controller->put_IsVisible(healthy && shown &&
                              bounds.right > bounds.left && bounds.bottom > bounds.top);
  }

  void Start(const std::filesystem::path& profile) {
    const auto weak = weak_from_this();
    const auto completion =
        Callback<ICoreWebView2CreateCoreWebView2EnvironmentCompletedHandler>(
            [weak](HRESULT status, ICoreWebView2Environment* base) -> HRESULT {
              const auto surface = weak.lock();
              if (!surface) return S_OK;
              ComPtr<ICoreWebView2Environment10> environment10;
              ComPtr<ICoreWebView2ControllerOptions> options;
              if (FAILED(status) || !base ||
                  FAILED(base->QueryInterface(IID_PPV_ARGS(&environment10))) ||
                  FAILED(environment10->CreateCoreWebView2ControllerOptions(&options)) ||
                  FAILED(options->put_IsInPrivateModeEnabled(TRUE))) {
                surface->Fail("WebView2 could not open a private browser session.");
                return S_OK;
              }
              surface->environment = base;
              const auto ready =
                  Callback<ICoreWebView2CreateCoreWebView2ControllerCompletedHandler>(
                      [weak](HRESULT controller_status,
                             ICoreWebView2Controller* created) -> HRESULT {
                        const auto active = weak.lock();
                        if (!active) {
                          if (created) created->Close();
                        } else if (FAILED(controller_status) || !created ||
                                   !active->Configure(created)) {
                          active->Fail("WebView2 could not start the local plugin surface.");
                        }
                        return S_OK;
                      });
              if (FAILED(environment10->CreateCoreWebView2ControllerWithOptions(
                      surface->parent, options.Get(), ready.Get()))) {
                surface->Fail("WebView2 could not create a browser controller.");
              }
              return S_OK;
            });
    if (FAILED(CreateCoreWebView2EnvironmentWithOptions(
            nullptr, profile.c_str(), nullptr, completion.Get()))) {
      Fail("Install or update Microsoft Edge WebView2 Runtime to open this panel.");
    }
  }

  bool Configure(ICoreWebView2Controller* created) {
    controller = created;
    controller->put_IsVisible(FALSE);
    ComPtr<ICoreWebView2Settings> settings;
    ComPtr<ICoreWebView2_3> mappings;
    ComPtr<ICoreWebView2_4> downloads;
    ComPtr<ICoreWebView2_18> external;
    if (FAILED(controller->get_CoreWebView2(&view)) ||
        FAILED(view->get_Settings(&settings)) || FAILED(view.As(&mappings)) ||
        FAILED(view.As(&downloads)) || FAILED(view.As(&external)) ||
        FAILED(settings->put_AreHostObjectsAllowed(FALSE)) ||
        FAILED(settings->put_AreDefaultScriptDialogsEnabled(FALSE)) ||
        FAILED(settings->put_AreDevToolsEnabled(FALSE)) ||
        FAILED(settings->put_AreDefaultContextMenusEnabled(FALSE)) ||
        FAILED(settings->put_IsStatusBarEnabled(FALSE)) ||
        FAILED(mappings->SetVirtualHostNameToFolderMapping(
            kHost, assets.c_str(), COREWEBVIEW2_HOST_RESOURCE_ACCESS_KIND_DENY))) {
      return false;
    }

    const auto weak = weak_from_this();
    EventRegistrationToken registration{};
    auto navigation = Callback<ICoreWebView2NavigationStartingEventHandler>(
        [weak](ICoreWebView2*, ICoreWebView2NavigationStartingEventArgs* args) -> HRESULT {
          const auto active = weak.lock();
          PWSTR uri = nullptr;
          const bool allowed = active && !active->started &&
                               SUCCEEDED(args->get_Uri(&uri)) && uri &&
                               std::wstring_view(uri) == kPage;
          CoTaskMemFree(uri);
          if (allowed) {
            active->started = true;
            return S_OK;
          }
          return args->put_Cancel(TRUE);
        });
    auto frames = Callback<ICoreWebView2NavigationStartingEventHandler>(
        [](ICoreWebView2*, ICoreWebView2NavigationStartingEventArgs* args) -> HRESULT {
          return args->put_Cancel(TRUE);
        });
    auto messages = Callback<ICoreWebView2WebMessageReceivedEventHandler>(
        [weak](ICoreWebView2*, ICoreWebView2WebMessageReceivedEventArgs* args) -> HRESULT {
          const auto active = weak.lock();
          if (!active || !active->healthy || !active->started) return S_OK;
          PWSTR source = nullptr;
          const bool trusted = SUCCEEDED(args->get_Source(&source)) && source &&
                               std::wstring_view(source) == kPage;
          CoTaskMemFree(source);
          if (!trusted) return S_OK;
          PWSTR json = nullptr;
          if (SUCCEEDED(args->get_WebMessageAsJson(&json)) && json &&
              wcsnlen_s(json, kMessageUnits + 1) <= kMessageUnits) {
            active->notify("message", Utf8FromUtf16(json));
          }
          CoTaskMemFree(json);
          return S_OK;
        });
    auto requests = Callback<ICoreWebView2WebResourceRequestedEventHandler>(
        [weak](ICoreWebView2*, ICoreWebView2WebResourceRequestedEventArgs* args) -> HRESULT {
          const auto active = weak.lock();
          if (!active) return S_OK;
          ComPtr<ICoreWebView2WebResourceRequest> request;
          PWSTR uri = nullptr;
          bool local = SUCCEEDED(args->get_Request(&request)) &&
                       SUCCEEDED(request->get_Uri(&uri)) && uri &&
                       std::wstring_view(uri).rfind(kOrigin, 0) == 0;
          CoTaskMemFree(uri);
          if (local) return S_OK;
          ComPtr<ICoreWebView2WebResourceResponse> blocked;
          const HRESULT status = active->environment->CreateWebResourceResponse(
              nullptr, 403, L"Blocked", L"", &blocked);
          if (FAILED(status)) return status;
          return args->put_Response(blocked.Get());
        });
    auto windows = Callback<ICoreWebView2NewWindowRequestedEventHandler>(
        [](ICoreWebView2*, ICoreWebView2NewWindowRequestedEventArgs* args) -> HRESULT {
          return args->put_Handled(TRUE);
        });
    auto permissions = Callback<ICoreWebView2PermissionRequestedEventHandler>(
        [](ICoreWebView2*, ICoreWebView2PermissionRequestedEventArgs* args) -> HRESULT {
          return args->put_State(COREWEBVIEW2_PERMISSION_STATE_DENY);
        });
    auto downloading = Callback<ICoreWebView2DownloadStartingEventHandler>(
        [](ICoreWebView2*, ICoreWebView2DownloadStartingEventArgs* args) -> HRESULT {
          args->put_Handled(TRUE);
          return args->put_Cancel(TRUE);
        });
    auto launching = Callback<ICoreWebView2LaunchingExternalUriSchemeEventHandler>(
        [](ICoreWebView2*, ICoreWebView2LaunchingExternalUriSchemeEventArgs* args) -> HRESULT {
          return args->put_Cancel(TRUE);
        });
    auto completed = Callback<ICoreWebView2NavigationCompletedEventHandler>(
        [weak](ICoreWebView2*, ICoreWebView2NavigationCompletedEventArgs* args) -> HRESULT {
          const auto active = weak.lock();
          BOOL success = FALSE;
          COREWEBVIEW2_WEB_ERROR_STATUS error{};
          if (active && SUCCEEDED(args->get_IsSuccess(&success)) && !success &&
              SUCCEEDED(args->get_WebErrorStatus(&error)) &&
              error != COREWEBVIEW2_WEB_ERROR_STATUS_OPERATION_CANCELED) {
            active->Fail("The local plugin page could not load.");
          }
          return S_OK;
        });
    auto failed = Callback<ICoreWebView2ProcessFailedEventHandler>(
        [weak](ICoreWebView2*, ICoreWebView2ProcessFailedEventArgs*) -> HRESULT {
          if (const auto active = weak.lock()) active->Fail("The plugin browser stopped.");
          return S_OK;
        });
    auto focus = Callback<ICoreWebView2MoveFocusRequestedEventHandler>(
        [weak](ICoreWebView2Controller*, ICoreWebView2MoveFocusRequestedEventArgs* args) -> HRESULT {
          if (const auto active = weak.lock()) {
            COREWEBVIEW2_MOVE_FOCUS_REASON reason{};
            args->get_Reason(&reason);
            SetFocus(active->parent);
            active->notify("focusOut", reason == COREWEBVIEW2_MOVE_FOCUS_REASON_PREVIOUS
                                           ? "previous" : "next");
          }
          return args->put_Handled(TRUE);
        });
    return SUCCEEDED(view->add_NavigationStarting(navigation.Get(), &registration)) &&
           SUCCEEDED(view->add_FrameNavigationStarting(frames.Get(), &registration)) &&
           SUCCEEDED(view->add_WebMessageReceived(messages.Get(), &registration)) &&
           SUCCEEDED(view->AddWebResourceRequestedFilter(L"*", COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL)) &&
           SUCCEEDED(view->add_WebResourceRequested(requests.Get(), &registration)) &&
           SUCCEEDED(view->add_NewWindowRequested(windows.Get(), &registration)) &&
           SUCCEEDED(view->add_PermissionRequested(permissions.Get(), &registration)) &&
           SUCCEEDED(downloads->add_DownloadStarting(downloading.Get(), &registration)) &&
           SUCCEEDED(external->add_LaunchingExternalUriScheme(launching.Get(), &registration)) &&
           SUCCEEDED(view->add_NavigationCompleted(completed.Get(), &registration)) &&
           SUCCEEDED(view->add_ProcessFailed(failed.Get(), &registration)) &&
           SUCCEEDED(controller->add_MoveFocusRequested(focus.Get(), &registration)) &&
           SUCCEEDED(view->Navigate(kPage));
  }
};

WebPanel::WebPanel(HWND parent, flutter::BinaryMessenger* messenger)
    : parent_(parent),
      channel_(messenger, "dolores/web-panel", &flutter::StandardMethodCodec::GetInstance()) {
  channel_.SetMethodCallHandler([this](const auto& call, auto result) {
    Handle(call, std::move(result));
  });
}

WebPanel::~WebPanel() {
  channel_.SetMethodCallHandler(nullptr);
  surface_.reset();
}

void WebPanel::Event(const std::string& method, const std::string& token,
                     const std::string& data) {
  channel_.InvokeMethod(method, std::make_unique<EncodableValue>(EncodableMap{
      {EncodableValue("token"), EncodableValue(token)},
      {EncodableValue("data"), EncodableValue(data)},
  }));
}

void WebPanel::Handle(const flutter::MethodCall<EncodableValue>& call,
                      std::unique_ptr<flutter::MethodResult<EncodableValue>> result) {
  const auto* input = std::get_if<EncodableMap>(call.arguments());
  const auto* token = input ? std::get_if<std::string>(Field(*input, "token")) : nullptr;
  if (!token || token->empty() || token->size() > 80) {
    result->Error("web-panel", "Plugin panel identity is missing.");
    return;
  }
  const auto& method = call.method_name();
  if (method == "open") {
    const auto assets = AssetFolder();
    const auto profile = BrowserProfile();
    std::error_code filesystem_error;
    if (assets.empty() || profile.empty() ||
        !std::filesystem::is_regular_file(assets / L"index.html", filesystem_error)) {
      result->Error("web-panel", "Local plugin assets are missing from the Windows bundle.");
      return;
    }
    surface_.reset();
    surface_ = std::make_shared<Surface>();
    surface_->parent = parent_;
    surface_->token = *token;
    surface_->assets = assets;
    surface_->notify = [this, id = *token](const auto& event, const auto& data) {
      Event(event, id, data);
    };
    surface_->Start(profile);
  } else if (!surface_ || surface_->token != *token) {
    result->Error("web-panel", "This plugin panel has closed.");
    return;
  } else if (method == "close") {
    surface_.reset();
  } else if (method == "show" || method == "hide") {
    surface_->shown = method == "show";
    surface_->SetBounds();
  } else if (method == "bounds") {
    const auto* box = std::get_if<EncodableList>(Field(*input, "bounds"));
    if (!box || box->size() != 4) {
      result->Error("web-panel", "Invalid plugin panel geometry.");
      return;
    }
    LONG sides[4];
    for (size_t index = 0; index < box->size(); ++index) {
      const auto* coordinate = std::get_if<int32_t>(&(*box)[index]);
      if (!coordinate || *coordinate < -32768 || *coordinate > 32768) {
        result->Error("web-panel", "Invalid plugin panel geometry.");
        return;
      }
      sides[index] = *coordinate;
    }
    surface_->bounds = {sides[0], sides[1], sides[2], sides[3]};
    surface_->SetBounds();
  } else if (method == "post") {
    const auto* json = std::get_if<std::string>(Field(*input, "json"));
    const auto wide = json ? WideJson(*json) : std::wstring{};
    if (wide.empty() || !surface_->healthy || !surface_->view ||
        FAILED(surface_->view->PostWebMessageAsJson(wide.c_str()))) {
      result->Error("web-panel", "The plugin page could not receive this update.");
      return;
    }
  } else if (method == "focus") {
    if (surface_->controller && surface_->shown) {
      surface_->controller->MoveFocus(COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC);
    }
  } else {
    result->NotImplemented();
    return;
  }
  result->Success();
}

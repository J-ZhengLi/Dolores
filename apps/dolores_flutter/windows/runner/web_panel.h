#ifndef RUNNER_WEB_PANEL_H_
#define RUNNER_WEB_PANEL_H_

#include <flutter/method_channel.h>
#include <flutter/standard_method_codec.h>
#include <windows.h>

#include <memory>

class WebPanel {
 public:
  WebPanel(HWND parent, flutter::BinaryMessenger* messenger);
  ~WebPanel();

 private:
  struct Surface;
  void Handle(const flutter::MethodCall<flutter::EncodableValue>& call,
              std::unique_ptr<flutter::MethodResult<flutter::EncodableValue>> result);
  void Event(const std::string& method, const std::string& token,
             const std::string& data = "");

  HWND parent_;
  flutter::MethodChannel<flutter::EncodableValue> channel_;
  std::shared_ptr<Surface> surface_;
};

#endif

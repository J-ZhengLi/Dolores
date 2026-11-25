set(WEBVIEW2_VERSION "1.0.4370.26")
set(WEBVIEW2_SHA256 "1c0dacac84b70109b3fd42f90c53a0ba942abc3a87590d7a4e0ccd86e4a06cf4")
set(WEBVIEW2_PACKAGE "microsoft.web.webview2.${WEBVIEW2_VERSION}.nupkg")
set(WEBVIEW2_ROOT "${CMAKE_CURRENT_BINARY_DIR}/webview2-${WEBVIEW2_VERSION}")

if(NOT EXISTS "${WEBVIEW2_ROOT}/ready")
  set(archive "${CMAKE_CURRENT_BINARY_DIR}/${WEBVIEW2_PACKAGE}")
  if(EXISTS "${archive}")
    file(SHA256 "${archive}" actual_sha)
  endif()
  if(NOT "${actual_sha}" STREQUAL "${WEBVIEW2_SHA256}")
    file(DOWNLOAD
      "https://api.nuget.org/v3-flatcontainer/microsoft.web.webview2/${WEBVIEW2_VERSION}/${WEBVIEW2_PACKAGE}"
      "${archive}" EXPECTED_HASH "SHA256=${WEBVIEW2_SHA256}" TLS_VERIFY ON
      TIMEOUT 90 INACTIVITY_TIMEOUT 30)
  endif()
  file(MAKE_DIRECTORY "${WEBVIEW2_ROOT}")
  execute_process(COMMAND "${CMAKE_COMMAND}" -E tar xf "${archive}"
    WORKING_DIRECTORY "${WEBVIEW2_ROOT}" RESULT_VARIABLE extract_result)
  if(NOT extract_result EQUAL 0)
    message(FATAL_ERROR "Could not unpack the pinned WebView2 SDK.")
  endif()
  file(WRITE "${WEBVIEW2_ROOT}/ready" "${WEBVIEW2_SHA256}")
endif()

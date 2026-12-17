cmake_minimum_required(VERSION 3.25)
project(CrystalOracle LANGUAGES CXX)

set(CMAKE_CXX_STANDARD 20)
set(CMAKE_CXX_STANDARD_REQUIRED ON)
set(CMAKE_MSVC_RUNTIME_LIBRARY "MultiThreaded")

set(CRYSTALPP_SRC "${CMAKE_CURRENT_LIST_DIR}/../../source/crystalpp-1.7.0/src")
file(GLOB CORE_SOURCES CONFIGURE_DEPENDS "${CRYSTALPP_SRC}/core/*.cpp")

add_executable(CrystalOracle dump.cpp ${CORE_SOURCES})
target_include_directories(CrystalOracle PRIVATE "${CRYSTALPP_SRC}")
target_compile_definitions(CrystalOracle PRIVATE UNICODE _UNICODE WIN32_LEAN_AND_MEAN NOMINMAX _CRT_SECURE_NO_WARNINGS)
if(MSVC)
    target_compile_options(CrystalOracle PRIVATE /utf-8 /W3 /permissive- /MP /EHsc /fp:precise)
endif()
target_link_libraries(CrystalOracle PRIVATE shell32 ole32)

// The constructors and destructors libc++ has on the std:: exception classes and GCC 4.2 lacks.
//
// Compiled by ios/build.rs like the older runtime (ios/cxxrt), whose std::logic_error and
// std::runtime_error both libraries share: an object is a vtable pointer and a pointer to its
// message in either one. The message is always made and freed as that runtime's std::string.
//
// On Apple arm64 constructors and destructors return `this`, and callers use it.
//
// Main parts, in order: constructors from a C string, from a libc++ std::string and from another
// error, assignment, and the derived classes' destructors.

#include <new>
#include <stdexcept>
#include <string>

namespace {

// Apple's arm64 libc++ std::string (alternate layout): 24 bytes. A long one starts with the
// pointer to its characters and has the top bit of its last byte set; a short one holds them.
const int APPLE_STRING_LAST_BYTE = 23;
const unsigned char APPLE_STRING_IS_LONG = 0x80;

const char* apple_characters(const void* string) {
  if (static_cast<const unsigned char*>(string)[APPLE_STRING_LAST_BYTE] & APPLE_STRING_IS_LONG)
    return *static_cast<const char* const*>(string);
  return static_cast<const char*>(string);
}

// The message's std::string, right after the vtable pointer. Copying and assigning go through it:
// the classes' own copy constructor and assignment are the very symbols defined below, so calling
// those would call itself.
std::string& message_of(void* error) {
  return *reinterpret_cast<std::string*>(static_cast<char*>(error) + sizeof(std::exception));
}

const std::string& message_of(const void* error) {
  return message_of(const_cast<void*>(error));
}

} // namespace

// The complete (C1) and base (C2) constructors are the same for a class without virtual bases; a
// derived class sets its own vtable pointer afterwards.
#define CONSTRUCTOR(Error, length, suffix, tag, parameter, message) \
  extern "C" std::Error* gamebridge_##Error##_##tag(std::Error* self, parameter) \
      __asm__("_ZNSt" #length #Error "C1" suffix); \
  extern "C" std::Error* gamebridge_##Error##_##tag(std::Error* self, parameter) { \
    return new (self) std::Error(message); \
  } \
  extern "C" std::Error* gamebridge_base_##Error##_##tag(std::Error* self, parameter) \
      __asm__("_ZNSt" #length #Error "C2" suffix) \
      __attribute__((alias("_ZNSt" #length #Error "C1" suffix)));

#define FROM_APPLE_STRING "ERKNSt3__112basic_stringIcNS0_11char_traitsIcEENS0_9allocatorIcEEEE"

#define ERROR_BASE(Error, length) \
  CONSTRUCTOR(Error, length, "EPKc", from_c, const char* what, std::string(what)) \
  CONSTRUCTOR(Error, length, FROM_APPLE_STRING, from_apple, const void* what, std::string(apple_characters(what))) \
  CONSTRUCTOR(Error, length, "ERKS_", from_copy, const std::Error* other, message_of(other)) \
  extern "C" std::Error* gamebridge_##Error##_assign(std::Error* self, const std::Error* other) \
      __asm__("_ZNSt" #length #Error "aSERKS_"); \
  extern "C" std::Error* gamebridge_##Error##_assign(std::Error* self, const std::Error* other) { \
    message_of(self) = message_of(other); \
    return self; \
  }

ERROR_BASE(logic_error, 11)
ERROR_BASE(runtime_error, 13)

// GCC leaves these destructors inline; libc++ games import them.
#define DESTRUCTOR(Error, length, Base) \
  extern "C" std::Base* gamebridge_##Error##_destroy(std::Base* self) __asm__("_ZNSt" #length #Error "D1Ev"); \
  extern "C" std::Base* gamebridge_##Error##_destroy(std::Base* self) { \
    self->std::Base::~Base(); \
    return self; \
  } \
  extern "C" std::Base* gamebridge_base_##Error##_destroy(std::Base* self) __asm__("_ZNSt" #length #Error "D2Ev") \
      __attribute__((alias("_ZNSt" #length #Error "D1Ev")));

DESTRUCTOR(length_error, 12, logic_error)
DESTRUCTOR(out_of_range, 12, logic_error)
DESTRUCTOR(domain_error, 12, logic_error)
DESTRUCTOR(invalid_argument, 16, logic_error)
DESTRUCTOR(range_error, 11, runtime_error)
DESTRUCTOR(overflow_error, 14, runtime_error)
DESTRUCTOR(underflow_error, 15, runtime_error)

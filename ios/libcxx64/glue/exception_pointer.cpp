// libc++'s std::exception_ptr and the few exception members that live in its libc++abi.
//
// Compiled by ../build.sh with libc++'s own sources. Uses LLVM's exception_pointer_cxxabi.ipp
// over ../runtime/exception_references.cc. It stands in for libc++'s exception.cpp and libc++abi's
// exception files, whose other classes the older runtime (ios/cxxrt) already defines.
//
// Main parts, in order: LLVM's exception_ptr, uncaught_exceptions, the constructors of
// bad_alloc, bad_array_new_length, bad_cast and bad_typeid, and __throw_runtime_error.

#include <cxxabi.h>
#include <exception>
#include <new>
#include <stdexcept>
#include <typeinfo>

using namespace __cxxabiv1;
#define HAVE_DEPENDENT_EH_ABI 1
#include "support/runtime/exception_pointer_cxxabi.ipp"

namespace std {

int uncaught_exceptions() noexcept { return static_cast<int>(__cxa_uncaught_exceptions()); }

bad_alloc::bad_alloc() noexcept {}

bad_array_new_length::bad_array_new_length() noexcept {}
bad_array_new_length::~bad_array_new_length() noexcept {}
const char* bad_array_new_length::what() const noexcept { return "bad_array_new_length"; }

bad_cast::bad_cast() noexcept {}
bad_typeid::bad_typeid() noexcept {}

} // namespace std

_LIBCPP_BEGIN_NAMESPACE_STD
// The rest of libc++'s stdexcept.cpp is the exception classes, which are the older runtime's.
_LIBCPP_NORETURN void __throw_runtime_error(const char* message) { throw runtime_error(message); }
_LIBCPP_END_NAMESPACE_STD

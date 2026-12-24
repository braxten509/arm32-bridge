// The libc++abi functions std::exception_ptr is made of, on the older runtime's exceptions.
//
// Compiled by ios/build.rs like the older runtime (ios/cxxrt), whose __cxa_throw, caught-exception
// stack and reference count (libsupc++/unwind-cxx.h) they use. libc++'s std::exception_ptr
// (../glue/exception_pointer.cpp) and the games call them.
//
// Main parts, in order: the reference count, taking and rethrowing the current exception, the
// uncaught-exception count and the installed handlers.

#include <exception>
#include <new>
#include <typeinfo>

#include "unwind-cxx.h"

using namespace __cxxabiv1;

extern std::new_handler __new_handler;

extern "C" void __cxa_increment_exception_refcount(void* object) throw() {
  if (object)
    __atomic_add_fetch(&__get_exception_header_from_obj(object)->referenceCount, 1, __ATOMIC_RELAXED);
}

extern "C" void __cxa_decrement_exception_refcount(void* object) throw() {
  if (!object)
    return;
  __cxa_exception* header = __get_exception_header_from_obj(object);
  if (__atomic_sub_fetch(&header->referenceCount, 1, __ATOMIC_ACQ_REL) != 0)
    return;
  if (header->exceptionDestructor)
    header->exceptionDestructor(object);
  __cxa_free_exception(object);
}

// The "own object" of a rethrown header is a pointer to the first object.
void __cxxabiv1::__gxx_release_primary(void* slot) {
  __cxa_decrement_exception_refcount(*static_cast<void**>(slot));
}

// The object of the exception being handled, with one more reference, or null when there is none.
extern "C" void* __cxa_current_primary_exception() throw() {
  __cxa_exception* header = __cxa_get_globals()->caughtExceptions;
  if (!header || !__is_gxx_exception_class(header->unwindHeader.exception_class))
    return 0;
  void* object = __gxx_thrown_object(header);
  __cxa_increment_exception_refcount(object);
  return object;
}

extern "C" void __cxa_rethrow_primary_exception(void* object) {
  if (!object)
    return;
  void** slot = static_cast<void**>(__cxa_allocate_exception(sizeof(void*)));
  *slot = object;
  __cxa_increment_exception_refcount(object);
  __cxa_throw(slot, __get_exception_header_from_obj(object)->exceptionType, __gxx_release_primary);
}

// Makes an exception object that was allocated but not thrown one that std::exception_ptr can hold
// (libc++'s make_exception_ptr): the first std::exception_ptr takes the first reference.
extern "C" void* __cxa_init_primary_exception(void* object, std::type_info* type, void (*destructor)(void*)) throw() {
  __cxa_exception* header = __get_exception_header_from_obj(object);
  header->exceptionType = type;
  header->exceptionDestructor = destructor;
  header->unexpectedHandler = __unexpected_handler;
  header->terminateHandler = __terminate_handler;
  header->referenceCount = 0;
  return header;
}

extern "C" unsigned int __cxa_uncaught_exceptions() throw() {
  return __cxa_get_globals()->uncaughtExceptions;
}

extern "C" bool __cxa_uncaught_exception() throw() {
  return __cxa_uncaught_exceptions() != 0;
}

// std::get_terminate and its partners are C++11: GCC 4.2's headers lack them.
extern "C" std::terminate_handler gamebridge_get_terminate() __asm__("_ZSt13get_terminatev");
extern "C" std::terminate_handler gamebridge_get_terminate() {
  return __terminate_handler;
}

extern "C" std::unexpected_handler gamebridge_get_unexpected() __asm__("_ZSt14get_unexpectedv");
extern "C" std::unexpected_handler gamebridge_get_unexpected() {
  return __unexpected_handler;
}

extern "C" std::new_handler gamebridge_get_new_handler() __asm__("_ZSt15get_new_handlerv");
extern "C" std::new_handler gamebridge_get_new_handler() {
  return __new_handler;
}

// C++17's operator new and delete with an alignment or a size, for 64-bit iPhone games.
//
// Compiled by ios/build.rs like the older runtime (ios/cxxrt), whose operator new they sit beside:
// the same allocator, new handler and std::bad_alloc. std::align_val_t does not exist in that
// runtime's C++98, so each function carries Apple's mangled name itself.
//
// Main parts, in order: the allocation loop, then new, nothrow new and delete for one object and
// for arrays, then the deletes that are told the size.

#include <cstdlib>
#include <new>

extern std::new_handler __new_handler;

namespace {

void* allocate(std::size_t size, std::size_t alignment) {
  if (size == 0)
    size = 1;
  if (alignment < sizeof(void*))
    alignment = sizeof(void*);
  void* block;
  while (::posix_memalign(&block, alignment, size) != 0) {
    std::new_handler handler = __new_handler;
    if (!handler)
      throw std::bad_alloc();
    handler();
  }
  return block;
}

void* allocate_or_null(std::size_t size, std::size_t alignment) throw() {
  try {
    return allocate(size, alignment);
  } catch (...) {
    return 0;
  }
}

} // namespace

#define NAMED(result, function, parameters, symbol) \
  extern "C" result function parameters __asm__(symbol); \
  extern "C" result function parameters

NAMED(void*, gamebridge_new_aligned, (std::size_t size, std::size_t alignment), "_ZnwmSt11align_val_t") {
  return allocate(size, alignment);
}

NAMED(void*, gamebridge_new_array_aligned, (std::size_t size, std::size_t alignment), "_ZnamSt11align_val_t") {
  return allocate(size, alignment);
}

NAMED(void*, gamebridge_new_aligned_nothrow, (std::size_t size, std::size_t alignment, const void*),
      "_ZnwmSt11align_val_tRKSt9nothrow_t") {
  return allocate_or_null(size, alignment);
}

NAMED(void*, gamebridge_new_array_aligned_nothrow, (std::size_t size, std::size_t alignment, const void*),
      "_ZnamSt11align_val_tRKSt9nothrow_t") {
  return allocate_or_null(size, alignment);
}

NAMED(void, gamebridge_delete_aligned, (void* block, std::size_t), "_ZdlPvSt11align_val_t") {
  std::free(block);
}

NAMED(void, gamebridge_delete_array_aligned, (void* block, std::size_t), "_ZdaPvSt11align_val_t") {
  std::free(block);
}

NAMED(void, gamebridge_delete_aligned_nothrow, (void* block, std::size_t, const void*),
      "_ZdlPvSt11align_val_tRKSt9nothrow_t") {
  std::free(block);
}

NAMED(void, gamebridge_delete_array_aligned_nothrow, (void* block, std::size_t, const void*),
      "_ZdaPvSt11align_val_tRKSt9nothrow_t") {
  std::free(block);
}

NAMED(void, gamebridge_delete_sized_aligned, (void* block, std::size_t, std::size_t), "_ZdlPvmSt11align_val_t") {
  std::free(block);
}

NAMED(void, gamebridge_delete_array_sized_aligned, (void* block, std::size_t, std::size_t),
      "_ZdaPvmSt11align_val_t") {
  std::free(block);
}

NAMED(void, gamebridge_delete_sized, (void* block, std::size_t), "_ZdlPvm") {
  std::free(block);
}

NAMED(void, gamebridge_delete_array_sized, (void* block, std::size_t), "_ZdaPvm") {
  std::free(block);
}

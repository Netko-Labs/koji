//! The few lines of LLVM that every program carries. The rest of what it stands
//! on is written in Kome, in `std/`.

/// Names of C's that `RUNTIME` declares, for `extern function` not to repeat.
pub const DECLARED: &[&str] = &["malloc", "realloc", "free", "dprintf", "_exit"];

pub const RUNTIME: &str = r#"%hdr = type { ptr, i64, i64 }

declare noalias ptr @malloc(i64) nounwind allockind("alloc,uninitialized") allocsize(0) "alloc-family"="malloc"
declare noalias ptr @realloc(ptr allocptr, i64) nounwind allockind("realloc") allocsize(1) "alloc-family"="malloc"
declare void @free(ptr allocptr) nounwind allockind("free") "alloc-family"="malloc"
declare i32 @dprintf(i32, ptr, ...) nounwind
declare void @_exit(i32) nounwind noreturn

@fmt.says = private constant [13 x i8] c"%s:%d: %.*s\0A\00"
@fmt.index = private constant [43 x i8] c"%s:%d: there is no %llu in a list of %llu\0A\00"
@fmt.slice = private constant [50 x i8] c"%s:%d: %llu to %llu is not within a list of %llu\0A\00"
@fmt.memory = private constant [15 x i8] c"out of memory\0A\00"

; Says where and what, and ends the program.
define internal void @kome.trap(ptr %file, i32 %line, ptr %text, i64 %size) cold noinline noreturn nounwind {
  %n = trunc i64 %size to i32
  call i32 (i32, ptr, ...) @dprintf(i32 2, ptr @fmt.says, ptr %file, i32 %line, i32 %n, ptr %text)
  call void @_exit(i32 101)
  unreachable
}

define internal void @kome.no_index(ptr %file, i32 %line, i64 %at, i64 %size) cold noinline noreturn nounwind {
  call i32 (i32, ptr, ...) @dprintf(i32 2, ptr @fmt.index, ptr %file, i32 %line, i64 %at, i64 %size)
  call void @_exit(i32 101)
  unreachable
}

define internal void @kome.no_slice(ptr %file, i32 %line, i64 %from, i64 %to, i64 %size) cold noinline noreturn nounwind {
  call i32 (i32, ptr, ...) @dprintf(i32 2, ptr @fmt.slice, ptr %file, i32 %line, i64 %from, i64 %to, i64 %size)
  call void @_exit(i32 101)
  unreachable
}

define internal noalias ptr @kome.room(i64 %count, i64 %size) nounwind {
  %all = call { i64, i1 } @llvm.umul.with.overflow.i64(i64 %count, i64 %size)
  %bytes = extractvalue { i64, i1 } %all, 0
  %much = extractvalue { i64, i1 } %all, 1
  br i1 %much, label %none, label %ask
ask:
  %p = call ptr @malloc(i64 %bytes)
  %failed = icmp eq ptr %p, null
  br i1 %failed, label %empty, label %ok
empty:
  %zero = icmp eq i64 %bytes, 0
  br i1 %zero, label %ok, label %none
none:
  call i32 (i32, ptr, ...) @dprintf(i32 2, ptr @fmt.memory)
  call void @_exit(i32 101)
  unreachable
ok:
  ret ptr %p
}

; Makes room for `need` in a list, twice what it had if that is more. A list
; without room of its own is only looking at what it has, so it gets a copy.
define internal void @kome.grow(ptr noalias %list, i64 %size, i64 %need) noinline nounwind {
  %lenp = getelementptr %hdr, ptr %list, i64 0, i32 1
  %capp = getelementptr %hdr, ptr %list, i64 0, i32 2
  %old = load ptr, ptr %list
  %len = load i64, ptr %lenp
  %cap = load i64, ptr %capp
  %twice = shl i64 %cap, 1
  %a = call i64 @llvm.umax.i64(i64 %twice, i64 %need)
  %new = call i64 @llvm.umax.i64(i64 %a, i64 4)
  %owned = icmp ne i64 %cap, 0
  br i1 %owned, label %more, label %first
first:
  %p = call ptr @kome.room(i64 %new, i64 %size)
  %used = mul i64 %len, %size
  call void @llvm.memcpy.p0.p0.i64(ptr %p, ptr %old, i64 %used, i1 false)
  br label %done
more:
  %all = call { i64, i1 } @llvm.umul.with.overflow.i64(i64 %new, i64 %size)
  %bytes = extractvalue { i64, i1 } %all, 0
  %much = extractvalue { i64, i1 } %all, 1
  br i1 %much, label %none, label %ask
ask:
  %q = call ptr @realloc(ptr %old, i64 %bytes)
  %failed = icmp eq ptr %q, null
  br i1 %failed, label %none, label %done
none:
  call i32 (i32, ptr, ...) @dprintf(i32 2, ptr @fmt.memory)
  call void @_exit(i32 101)
  unreachable
done:
  %there = phi ptr [ %p, %first ], [ %q, %ask ]
  store ptr %there, ptr %list
  store i64 %new, ptr %capp
  ret void
}
!0 = !{}
!1 = !{!"branch_weights", i32 1000000, i32 1}
!2 = !{i8 0, i8 2}
!3 = !{!"branch_weights", i32 1, i32 1000}
"#;

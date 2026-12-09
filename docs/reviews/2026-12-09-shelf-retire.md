# Every playlist tree taken down is freed (2026-12-09)

Branch `ogranak/shelf-retire`, from main `95060c6`.

## Why

The outside review of main `f68993c` (2026-12-09), finding 6, is finding 8 of the review
of main `2993aac`, left open there. It was checked against the code and holds.

Each stick's playlist tree reaches the Library through one pointer. The client task
swaps in the new tree; the engine and the screen read it inside `with_shelf`. A tree
taken down waited in one slot per stick until no read was in. When a new tree came down
while the slot was still full, `publish_shelf`:

- spun up to 10 000 times, freeing the slot whenever no read was in;
- then put the new tree in the slot anyway, and the tree already there was never freed.

So two catalogs of one stick during one long read lost the first tree for good, and the
client task could spin while it waited. Reads take microseconds and catalogs come
seconds apart, so neither has been seen on the board. How often it happens has not been
measured.

## The change

In `firmware-idf/legacy-jc1060/rust-core/src/deck_view.rs`:

- A tree taken down goes onto one list (`RETIRED`), newest first. The list holds every
  tree taken down, of both sticks, however many come down during one read. A node holds
  its tree raw, not as a `Box`, because a read that began earlier may still hold it.
- `publish_shelf` no longer waits: it pushes the old tree and tries to free.
- `reclaim_shelves` takes the whole list once no read is in and frees every tree on it.
  The client task calls it on each turn, as before.
- Only the client task pushes and frees, so the list needs no lock. Reads never look at
  it. The ordering between a read and a free is the same as before: the swap, the
  readers' count and its check are all `SeqCst`.

## Tests

- `deck_view/tests.rs`:
  - `every_tree_taken_down_during_one_read_is_kept_and_then_freed`: during one read,
    USB 1 gets a new tree and then none, and USB 2 gets none. All three trees taken down
    stay on the list while the read holds the first, and all are freed after it.
  - `a_tree_taken_down_is_freed_once_no_read_holds_it` now counts the list.
- Rust checks for the board (fmt, clippy, all test runs).

Not on the board: there is no way there to hold a read across two catalogs.

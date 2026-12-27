# Making the evaluator faster

## Done on 2026-12-27

| Change | Where | Time for 16 heavy designs |
|---|---|---|
| Before | | 15.2 s |
| Thin LTO, `codegen-units = 1` | `Cargo.toml` | 14.6 s |
| No list of contexts in `Session::search`, no `Rc` cloning in `find_variable` | `context.rs`, `Context::chain` | 13.7 s |
| A quick hash for tables of names, among them the libraries | `hash.rs` | 13.0 s |

About 15 % less time in all, 10 to 17 % for a single design. BOSL2's `fractal_tree` went from 12.3 to 10.3 s, measured in turns.

- Timed: evaluation only (`-o x.csg`), best of three, processor time. BOSL2's examples, its 976 test scripts (gathered in 51 files) and a dragon.
- **Output is the same**, byte for byte, messages included, for all 62 files. All 116 unit tests pass. The comparison with the original has the same result as before: 3206 of 3216.
- A full build takes about a minute, longer than before, because of the first change.
- `Context::chain` has the only `unsafe` of the core. It walks the parents without cloning them; the reason why that is sound stands beside it.
- **mimalloc** was not added, as it is C code. Memory takes about a fifth to two fifths of the time, so it could help. That is a separate decision, best taken after steps 3 and 4 below, which avoid much of that work.

## Where the time goes now

Samples of four heavy designs, roughly sorted by function, evaluation thread only:

| | Share |
|---|---|
| Finding names (comparing, hashing, walking the contexts) | 19 to 25 % |
| Getting and freeing memory | 18 to 40 % |
| Contexts and arguments | 6 to 21 % |
| Copying values | 6 to 12 % |
| The rest: the evaluation itself | 22 to 41 % |

So slots alone cannot make it more than about a quarter faster. The larger gain is that slots make contexts and arguments cheap as well: a call today builds a list of names, a temporary context, and then moves everything into the real one.

## Proposal: names become slots before evaluation

Today `width` is looked up by comparing its text in each context, from the inside out. The place where it will be found is mostly known once the file is read. A pass after the parser would write it down: "2 contexts out, slot 3".

### What makes it harder than it sounds

These rules of the language have to stay exactly as they are:

1. **A name can be read before it is set.** Then the one further out counts. So a name gets a list of places, and an empty slot means "go on to the next".
2. **Calls can add names.** `f(x = 1, extra = 2)` makes `extra` visible inside `f` even if `f` has no such parameter. Only a warning tells. Such a context is marked, and lookups through it go by name, as today.
3. **`$` names follow the calls, not the text.** They stay as they are at first.
4. **Functions and variables share a search.** `f(x)` may be a function, a builtin, or a variable that holds a function, and the innermost wins, level by level.
5. **Some modules make contexts and some do not** (`let`, `for`), and a design may define its own module with such a name. The pass must look for that first.
6. **Methods of objects** get an extra context around them, and a C-style `for` puts its contexts in another order. Both shift the count of levels.
7. **`use`d libraries** evaluate their variables anew for each call from outside.
8. **Messages** need the names, so they are kept beside the slots.

### Steps

Each step ends with all tests passing and the same output for all BOSL2 files, and can be the last one.

| Step | What | Expected gain* | Risk | Size |
|---|---|---|---|---|
| 1 | **Numbers for names.** Every name in the program gets one number when it is read; tables and comparisons use it | 8 to 12 % | Low | M |
| 2 | **Slots for plain variables** in functions, `let`, `for` and modules, with the way back to names for the cases above | 5 to 10 % | Middle | L |
| 3 | **Calls that write their arguments straight into slots**, without lists of names and temporary contexts | 10 to 15 % | Middle | M |
| 4 | **Small contexts without a separate piece of memory** for their variables | 5 to 10 % | Low | S |
| 5 | **Remember which function a call means**, where nothing can change it | 3 to 6 % | Middle | M |
| 6 | **A stack per `$` name** in place of searching the calls | Depends on the design; most for deep recursion | Middle | M |

\* Estimates from the shares above, not measurements. All together perhaps 1.4 to 1.7 times as fast.

### How it is kept correct

- **A checking mode** while it is being built: every lookup is done both ways, and any difference stops the program. It runs over the comparison tests and all BOSL2 files, and is not part of the finished program.
- New unit tests for each of the eight rules above, written before step 2, with results taken from the evaluator as it is now.
- Time and output of the 62 files after each step. A step that gains less than 3 % is taken out again.

### Recommendation

Do steps 1, 3 and 4 first: most of the gain for the least risk, and useful without slots. Then measure again and decide about 2, 5 and 6. Step 3 then writes by number instead of by slot, and changes little when slots come.

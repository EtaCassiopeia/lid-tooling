---------------------------- MODULE LspReload ----------------------------
(* lid-lsp live reload (crates/lid-lsp/src/server.rs at 880c790).

   schedule_reload  (server.rs:248)  bumps reload_gen, spawns reload(g)
   reload           (server.rs:358)  sleeps RELOAD_DEBOUNCE, drops if g stale
   reload_now       (server.rs:369)  load on a blocking thread, then
                                      `if !current() return Superseded`,
                                      then store_repo (repo.write) and
                                      publish_workspace (publish_lock)
   navigator edit   (server.rs:457)  writes files, bumps reload_gen and calls
                                      reload_now(g) directly: no debounce

   Every `.await` between the generation check and the end of the publish is
   an interleaving point. Time is not modelled, so the debounce is just one
   more step that may be overtaken.

   AtomicApply = FALSE models the code as it is: check, store and publish are
   three steps. AtomicApply = TRUE models the fix: they are one step under
   publish_lock. GenCheck = FALSE is the vacuity mutant: no generation check. *)
EXTENDS Naturals, FiniteSets

CONSTANTS MaxEvents, AtomicApply, GenCheck

VARIABLES disk,        \* version of the files on disk
          gen,         \* reload_gen
          tasks,       \* in-flight reloads: [g, phase, snap]
          repo,        \* version in the cached snapshot (State.repo)
          repoGen,     \* generation that stored it
          published,   \* version the client last received diagnostics for
          maxStored,   \* highest generation ever stored (history variable)
          events

vars == <<disk, gen, tasks, repo, repoGen, published, maxStored, events>>

Phases == {"sleep", "toload", "loaded", "checked", "stored"}

Init == /\ disk = 0 /\ gen = 0 /\ tasks = {}
        /\ repo = 0 /\ repoGen = 0 /\ published = 0 /\ maxStored = 0
        /\ events = 0

Current(t) == ~GenCheck \/ gen = t.g

\* didSave / didChangeWatchedFiles: a change on disk and a debounced reload.
FileEvent == /\ events < MaxEvents
             /\ events' = events + 1
             /\ disk' = disk + 1
             /\ gen' = gen + 1
             /\ tasks' = tasks \cup {[g |-> gen + 1, phase |-> "sleep", snap |-> 0, nav |-> FALSE]}
             /\ UNCHANGED <<repo, repoGen, published, maxStored>>

\* lid.navigator.*: edit the files, then reload_now with no debounce. edit_lock
\* (server.rs:463) is held across the edit and its reload, so edits do not
\* overlap each other; they do overlap event-driven reloads.
NavigatorEdit == /\ events < MaxEvents
                 /\ ~\E t \in tasks : t.nav
                 /\ events' = events + 1
                 /\ disk' = disk + 1
                 /\ gen' = gen + 1
                 /\ tasks' = tasks \cup {[g |-> gen + 1, phase |-> "toload", snap |-> 0, nav |-> TRUE]}
                 /\ UNCHANGED <<repo, repoGen, published, maxStored>>

Set(t, u) == tasks' = (tasks \ {t}) \cup {u}
Drop(t)   == tasks' = tasks \ {t}

Wake(t) == /\ t.phase = "sleep"
           /\ IF Current(t) THEN Set(t, [t EXCEPT !.phase = "toload"]) ELSE Drop(t)
           /\ UNCHANGED <<disk, gen, repo, repoGen, published, maxStored, events>>

Load(t) == /\ t.phase = "toload"
           /\ Set(t, [t EXCEPT !.phase = "loaded", !.snap = disk])
           /\ UNCHANGED <<disk, gen, repo, repoGen, published, maxStored, events>>

\* As the code is: the check, then (after awaits) the store, then the publish.
Check(t) == /\ ~AtomicApply /\ t.phase = "loaded"
            /\ IF Current(t) THEN Set(t, [t EXCEPT !.phase = "checked"]) ELSE Drop(t)
            /\ UNCHANGED <<disk, gen, repo, repoGen, published, maxStored, events>>

Store(t) == /\ ~AtomicApply /\ t.phase = "checked"
            /\ repo' = t.snap /\ repoGen' = t.g
            /\ maxStored' = IF t.g > maxStored THEN t.g ELSE maxStored
            /\ Set(t, [t EXCEPT !.phase = "stored"])
            /\ UNCHANGED <<disk, gen, published, events>>

Publish(t) == /\ ~AtomicApply /\ t.phase = "stored"
              /\ published' = t.snap
              /\ Drop(t)
              /\ UNCHANGED <<disk, gen, repo, repoGen, maxStored, events>>

\* The fix: check, store and publish as one step under publish_lock.
Apply(t) == /\ AtomicApply /\ t.phase = "loaded"
            /\ IF Current(t)
                 THEN /\ repo' = t.snap /\ repoGen' = t.g /\ published' = t.snap
                      /\ maxStored' = IF t.g > maxStored THEN t.g ELSE maxStored
                 ELSE UNCHANGED <<repo, repoGen, published, maxStored>>
            /\ Drop(t)
            /\ UNCHANGED <<disk, gen, events>>

Next == \/ FileEvent \/ NavigatorEdit
        \/ \E t \in tasks : Wake(t) \/ Load(t) \/ Check(t) \/ Store(t) \/ Publish(t) \/ Apply(t)

Spec == Init /\ [][Next]_vars

TypeOK == /\ disk \in 0..MaxEvents /\ gen \in 0..MaxEvents
          /\ \A t \in tasks : t.phase \in Phases

(* (a) An older reload never overwrites a newer one: the cached snapshot is
   always the newest generation ever stored. *)
NoOlderOverwrite == repoGen = maxStored

(* (b) Once no reload is in flight, the snapshot and the published
   diagnostics are those of the files on disk. The last change always has a
   reload that cannot be superseded, so quiescence means it was applied. *)
QuiescentFresh == tasks = {} => (repo = disk /\ published = disk)
=============================================================================

----------------------------- MODULE LspLoad -----------------------------
(* How lid-lsp loads a project (crates/lid-lsp/src/server.rs): discovery,
   reloads, loads that fail, panic or find no project, and Navigator edits
   that retry. Open buffers are in LspBuffers.tla.

   schedule_reload        Notify, and LoseRoot in ApplyDisc
   reload, reload_now     Wake, Start, Load, ApplyReload
   get_repo               Request
   discover_and_store     Request, LoadDisc, ApplyDisc
   run_navigator_command  NavEdit, NavBump, NavLoad, NavApply

   A section under publish_lock is one step: it reads reload_gen once, and
   only its holder writes the repo, the findings, the load error and the
   summary. A load reads the disk at one instant. That is safe only because
   every write is followed by a file event, which this module assumes: a
   write that sends none, or whose event the server ignores, is not covered.
   A write before the client watches the files sends none, so the server
   reloads once the client does: that is the event, taken late. So is a file
   event during a discovery, which waits for it; a save does not wait.
   One event is ignored wrongly: that of a baseline which only the load in
   progress names. A reload that moves settings.baseline is followed by
   another, which is that event taken late.

   ReloadGenCheck, ReloadRootCheck, DiscGenCheck, DiscRepoCheck,
   DiscKeepsKnown, PanicSetsError and WsRootFallback are TRUE in the code,
   LostRoot is "reload" and NavRetry is "bump"; any other value is a
   mutant. *)
EXTENDS Integers, FiniteSets

CONSTANTS MaxWrites, MaxRequests, MaxEdits, MaxPanics,
          WsRoot,          \* the client's workspace root: "inside" the project, "above" it or "none"
          Hints,           \* where requests come from: "inside" the project, "outside" it
          ReloadGenCheck,  \* a reload checks reload_gen
          ReloadRootCheck, \* a reload gives way to a discovery that set repo_root meanwhile
          DiscGenCheck,    \* a discovery checks reload_gen
          DiscRepoCheck,   \* a discovery gives way to a stored repo
          DiscKeepsKnown,  \* a discovery that finds no project leaves a known one alone
          LostRoot,        \* a superseded discovery records its root and requests a "reload",
                           \* only records the "root", or does neither: "drop"
          PanicSetsError,  \* a panicked load sets the load error and the summary
          WsRootFallback,  \* a reload starts from the workspace root when repo_root is not set
          NavRetry         \* a superseded edit takes a new generation ("bump"), the "same" or "none"

VARIABLES disk,        \* [v, kind]
          pending,     \* writes whose event has not arrived
          gen,         \* reload_gen
          tasks,       \* reloads in flight: [g, phase, root, known, snap]
          disc,        \* discoveries, by request; 0 is the one from `initialized`
          nav,         \* the Navigator edit: [phase, wrote, g, known, snap, applied, answer]
          repo,        \* version of the stored repo, 0 for none
          diags,       \* findings, stored and published
          loadErr,     \* last_load_error
          summary,     \* the last lid/checkSummary
          rootKnown,   \* repo_root is set
          writes, requests, edits, panics,
          last,        \* history: the last load applied
          sawProject   \* history: a discovery loaded the project, or failed to

server == <<repo, diags, loadErr, summary, rootKnown, last>>
counters == <<writes, requests, edits, panics>>
vars == <<disk, pending, gen, tasks, disc, nav, server, counters, sawProject>>

\* "good" loads, "bad" does not, "gone" has no index.yaml.
Kinds == {"good", "bad", "gone"}
None == [v |-> 0, kind |-> "none"]
NoProject == [v |-> 0, kind |-> "gone"]
Internal == [v |-> 0, kind |-> "internal"]

NoDisc == [phase |-> "idle", hint |-> "none", g |-> 0, snap |-> None]
NoNav == [phase |-> "idle", wrote |-> 0, g |-> 0, known |-> FALSE, snap |-> None,
          applied |-> 0, answer |-> "none"]

Sleeping(g) == [g |-> g, phase |-> "sleep", root |-> "none", known |-> FALSE, snap |-> None]

\* The reloads that go on when gen is raised. In the code they all do, but
\* gen only grows, so with the check none of them is ever applied: they are
\* dropped here, for fewer states.
StillRunning == IF ReloadGenCheck THEN {} ELSE tasks

Init == /\ disk \in [v : {1}, kind : Kinds]
        /\ pending = 0 /\ gen = 0 /\ tasks = {}
        /\ disc = [d \in 0..MaxRequests |->
                     IF d = 0 /\ WsRoot # "none"
                       THEN [NoDisc EXCEPT !.phase = "toload", !.hint = WsRoot]
                       ELSE NoDisc]
        /\ nav = NoNav
        /\ repo = 0 /\ diags = None /\ loadErr = None /\ summary = None
        /\ rootKnown = FALSE /\ last = None /\ sawProject = FALSE
        /\ writes = 0 /\ requests = 0 /\ edits = 0 /\ panics = 0

\* What a load that starts at `from` finds. Discovery walks up from there.
Found(from) == IF from = "inside" THEN disk ELSE NoProject

Root == IF rootKnown THEN "inside" ELSE IF WsRootFallback THEN WsRoot ELSE "none"

---------------------------------------------------------------------------
(* Files and their events. *)

Write(k) == /\ writes < MaxWrites
            /\ writes' = writes + 1
            /\ disk' = [v |-> disk.v + 1, kind |-> k]
            /\ pending' = pending + 1
            /\ UNCHANGED <<gen, tasks, disc, nav, server, requests, edits, panics, sawProject>>

Notify == /\ pending > 0
          /\ pending' = pending - 1
          /\ gen' = gen + 1
          /\ tasks' = StillRunning \cup {Sleeping(gen + 1)}
          /\ UNCHANGED <<disk, disc, nav, server, counters, sawProject>>

---------------------------------------------------------------------------
(* What applying a load changes. The caller holds publish_lock. *)

Outcome(snap, discovery) ==
  /\ last' = snap
  /\ CASE snap.kind = "good" ->
            /\ repo' = snap.v /\ diags' = snap /\ loadErr' = None /\ summary' = snap
            /\ rootKnown' = TRUE
       [] snap.kind = "bad" ->
            /\ diags' = snap /\ loadErr' = snap /\ summary' = snap
            /\ rootKnown' = TRUE
            /\ UNCHANGED repo
       [] snap.kind = "gone" ->
            \* A discovery stores no repo and no findings. An error it
            \* clears is from a panic: see KeepsKnown.
            /\ summary' = NoProject
            /\ IF discovery
                 THEN /\ loadErr' = IF DiscKeepsKnown THEN None ELSE loadErr
                      /\ UNCHANGED <<repo, diags>>
                 ELSE repo' = 0 /\ diags' = None /\ loadErr' = None
            /\ UNCHANGED rootKnown
       [] snap.kind = "internal" ->
            /\ IF PanicSetsError
                 THEN loadErr' = Internal /\ summary' = Internal
                 ELSE UNCHANGED <<loadErr, summary>>
            /\ UNCHANGED <<repo, diags, rootKnown>>

---------------------------------------------------------------------------
(* Reloads. *)

Set(t, u) == tasks' = (tasks \ {t}) \cup {u}
Drop(t) == tasks' = tasks \ {t}
Current(t) == gen = t.g \/ ~ReloadGenCheck

\* A discovery set repo_root after r chose its root. It read the disk after
\* the change that asked for r, or it would have been superseded.
Outrun(r) == ReloadRootCheck /\ rootKnown /\ ~r.known

Wake(t) == /\ t.phase = "sleep"
           /\ IF Current(t) THEN Set(t, [t EXCEPT !.phase = "start"]) ELSE Drop(t)
           /\ UNCHANGED <<disk, pending, gen, disc, nav, server, counters, sawProject>>

Start(t) == /\ t.phase = "start"
            /\ IF Root = "none"
                 THEN Drop(t)
                 ELSE Set(t, [t EXCEPT !.phase = "toload", !.root = Root, !.known = rootKnown])
            /\ UNCHANGED <<disk, pending, gen, disc, nav, server, counters, sawProject>>

Load(t) == /\ t.phase = "toload"
           /\ \/ /\ Set(t, [t EXCEPT !.phase = "loaded", !.snap = Found(t.root)])
                 /\ UNCHANGED panics
              \/ /\ panics < MaxPanics /\ panics' = panics + 1
                 /\ Set(t, [t EXCEPT !.phase = "loaded", !.snap = Internal])
           /\ UNCHANGED <<disk, pending, gen, disc, nav, server, writes, requests, edits, sawProject>>

ApplyReload(t) == /\ t.phase = "loaded"
                  /\ IF Current(t) /\ ~Outrun(t)
                       THEN Outcome(t.snap, FALSE)
                       ELSE UNCHANGED server
                  /\ Drop(t)
                  /\ UNCHANGED <<disk, pending, gen, disc, nav, counters, sawProject>>

---------------------------------------------------------------------------
(* Discoveries. A request starts one when no repo is stored. *)

Request(h) == /\ requests < MaxRequests
              /\ requests' = requests + 1
              /\ disc' = IF repo # 0
                           THEN disc
                           ELSE [disc EXCEPT ![requests + 1] =
                                   [phase |-> "toload", hint |-> h, g |-> gen, snap |-> None]]
              /\ UNCHANGED <<disk, pending, gen, tasks, nav, server, writes, edits, panics, sawProject>>

LoadDisc(d) == /\ disc[d].phase = "toload"
               /\ \/ LET found == Found(disc[d].hint)
                     IN /\ disc' = [disc EXCEPT ![d].phase = "loaded", ![d].snap = found]
                        /\ sawProject' = (sawProject \/ found.kind \in {"good", "bad"})
                        /\ UNCHANGED panics
                  \/ /\ panics < MaxPanics /\ panics' = panics + 1
                     /\ disc' = [disc EXCEPT ![d].phase = "loaded", ![d].snap = Internal]
                     /\ UNCHANGED sawProject
               /\ UNCHANGED <<disk, pending, gen, tasks, nav, server, writes, requests, edits>>

\* A discovery that found no project says nothing about a project already
\* known. An error without a root is from a panic: it stays if a reload can
\* start and settle it.
KeepsKnown(snap) == /\ DiscKeepsKnown
                    /\ snap.kind = "gone"
                    /\ rootKnown \/ (loadErr # None /\ WsRoot # "none")

\* A superseded discovery that found the project, whose root no reload knows.
LoseRoot(snap) ==
  IF LostRoot # "drop" /\ snap.kind \in {"good", "bad"} /\ ~rootKnown
    THEN /\ rootKnown' = TRUE
         /\ UNCHANGED <<repo, diags, loadErr, summary, last>>
         /\ IF LostRoot = "reload"
              THEN gen' = gen + 1 /\ tasks' = StillRunning \cup {Sleeping(gen + 1)}
              ELSE UNCHANGED <<gen, tasks>>
    ELSE UNCHANGED <<server, gen, tasks>>

ApplyDisc(d) == /\ disc[d].phase = "loaded"
                /\ IF /\ gen = disc[d].g \/ ~DiscGenCheck
                      /\ repo = 0 \/ ~DiscRepoCheck
                     THEN /\ IF KeepsKnown(disc[d].snap)
                               THEN UNCHANGED server
                               ELSE Outcome(disc[d].snap, TRUE)
                          /\ UNCHANGED <<gen, tasks>>
                     ELSE LoseRoot(disc[d].snap)
                /\ disc' = [disc EXCEPT ![d] = NoDisc]
                /\ UNCHANGED <<disk, pending, nav, counters, sawProject>>

---------------------------------------------------------------------------
(* Navigator edits. edit_lock is held until the answer, so there is one. *)

NavEdit == /\ nav.phase \in {"idle", "answered"}
           /\ edits < MaxEdits
           /\ edits' = edits + 1
           /\ IF Found(Root).kind = "good"
                THEN /\ disk' = [v |-> disk.v + 1, kind |-> "good"]
                     /\ pending' = pending + 1
                     /\ nav' = [NoNav EXCEPT !.phase = "bump", !.wrote = disk.v + 1]
                ELSE /\ nav' = [NoNav EXCEPT !.phase = "answered", !.answer = "error"]
                     /\ UNCHANGED <<disk, pending>>
           /\ UNCHANGED <<gen, tasks, disc, server, writes, requests, panics, sawProject>>

NavBump == /\ nav.phase = "bump"
           /\ gen' = gen + 1
           /\ nav' = [nav EXCEPT !.phase = "toload", !.g = gen + 1]
           /\ tasks' = StillRunning
           /\ UNCHANGED <<disk, pending, disc, server, counters, sawProject>>

NavLoad == /\ nav.phase = "toload"
           /\ \/ /\ nav' = [nav EXCEPT !.phase = "loaded", !.known = rootKnown, !.snap = Found(Root)]
                 /\ UNCHANGED panics
              \/ /\ panics < MaxPanics /\ panics' = panics + 1
                 /\ nav' = [nav EXCEPT !.phase = "loaded", !.known = rootKnown, !.snap = Internal]
           /\ UNCHANGED <<disk, pending, gen, tasks, disc, server, writes, requests, edits, sawProject>>

\* Fields that are no longer read are reset, for fewer states.
NavAnswer(answer, applied) ==
  nav' = [NoNav EXCEPT !.phase = "answered", !.wrote = nav.wrote, !.answer = answer, !.applied = applied]

NavAgain(phase) == nav' = [nav EXCEPT !.phase = phase, !.known = FALSE, !.snap = None]

NavApply == /\ nav.phase = "loaded"
            /\ IF gen = nav.g /\ ~Outrun(nav)
                 THEN /\ Outcome(nav.snap, FALSE)
                      /\ NavAnswer(IF nav.snap = Internal THEN "warning" ELSE "ok", nav.snap.v)
                 ELSE /\ UNCHANGED server
                      /\ CASE NavRetry = "bump" -> NavAgain("bump")
                           [] NavRetry = "same" -> NavAgain("toload")
                           [] NavRetry = "none" -> NavAnswer("ok", 0)
            /\ UNCHANGED <<disk, pending, gen, tasks, disc, counters, sawProject>>

---------------------------------------------------------------------------
ReloadStep == \E t \in tasks : Wake(t) \/ Start(t) \/ Load(t) \/ ApplyReload(t)
NavStep == NavBump \/ NavLoad \/ NavApply

Next == \/ \E k \in Kinds : Write(k)
        \/ Notify
        \/ ReloadStep
        \/ \E h \in Hints : Request(h)
        \/ \E d \in 0..MaxRequests : LoadDisc(d) \/ ApplyDisc(d)
        \/ NavEdit
        \/ NavStep

Spec == Init /\ [][Next]_vars

\* For NavAnswered. Writes and requests need not happen; what was started
\* goes on.
FairSpec == Spec /\ WF_vars(Notify) /\ WF_vars(ReloadStep) /\ WF_vars(NavStep)

---------------------------------------------------------------------------
Quiet == /\ pending = 0
         /\ tasks = {}
         /\ \A d \in 0..MaxRequests : disc[d].phase = "idle"
         /\ nav.phase \in {"idle", "answered"}

TypeOK == /\ disk.kind \in Kinds
          /\ repo \in 0..disk.v
          /\ \A t \in tasks : t.g \in 1..gen /\ t.phase \in {"sleep", "start", "toload", "loaded"}
          /\ {diags.kind, loadErr.kind} \subseteq {"none", "good", "bad", "internal"}
          /\ {summary.kind, last.kind} \subseteq Kinds \cup {"none", "internal"}

(* Once nothing is in flight, the snapshot, the findings, the load error and
   the summary all describe the files on disk. A project that does not load
   keeps its last good snapshot. *)
QuiescentConsistent ==
  /\ Quiet
  /\ rootKnown \/ WsRoot = "inside"
  /\ last.kind \notin {"none", "internal"}
  => CASE disk.kind = "good" -> repo = disk.v /\ diags = disk /\ loadErr = None /\ summary = disk
       [] disk.kind = "bad" -> diags = disk /\ loadErr = disk /\ summary = disk
       [] disk.kind = "gone" -> repo = 0 /\ diags = None /\ loadErr = None /\ summary = NoProject

(* A load that panicked is reported, not passed over in silence. *)
PanicShown == Quiet /\ last = Internal => loadErr = Internal /\ summary = Internal

(* The summary shows a load error exactly while there is one. *)
SummaryAgrees == Quiet => (loadErr # None <=> summary.kind \in {"bad", "internal"})

(* A discovery never replaces a stored repo, which may be newer. A reload
   can replace a newer one: a discovery of its own generation that read the
   disk after it. The event of that write is then still to come, and its
   reload stores the newer files again (QuiescentConsistent). *)
RepoNotRediscovered ==
  [][\A d \in 0..MaxRequests :
       disc[d].phase = "loaded" /\ disc'[d].phase = "idle" /\ repo # 0 => repo' = repo]_vars

(* A project that a discovery found is not left unloaded because a reload
   superseded that discovery. *)
NoLostDiscovery == Quiet /\ sawProject /\ disk.kind = "good" /\ panics = 0 => repo # 0

(* An edit answered without a warning is in the snapshot. *)
NavInSnapshot == nav.answer = "ok" => nav.applied >= nav.wrote

(* An edit gets its answer once file events stop. *)
NavAnswered == nav.phase = "bump" ~> nav.phase = "answered"
=============================================================================

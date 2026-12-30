---------------------------- MODULE LspBuffers ----------------------------
(* What lid-lsp publishes for a file while its buffer is opened, edited and
   closed during loads (crates/lid-lsp/src/server.rs). Which load is applied
   is in LspLoad.tla; here at most one reload is in flight.

   did_open, did_change      Edit
   did_close                 Close, CloseReadLive, ClosePublish
   get_repo                  the first step of Edit, Hover
   publish_diagnostics_for   ReadBuffer, ReadLive, Publish
   discover_and_store        Load, ApplyStore, ApplyPublish
   schedule_reload           Save
   reload_now                Load, ApplyStore, ApplyPublish

   Two files: the live staleness of both depends on the text of `a` only. So
   a buffer change in `a` computes it again (refresh_live), and one in `b`
   uses the stored one.

   A file has one URI here. That its findings move with the URI it is open by
   is checked by the tests of server.rs (shown_uris): what is shown where is
   read and written under publish_lock only.

   A section under publish_lock is more than one step, because the document
   store is not under that lock: an edit can arrive between two reads.

   The order of the lock matters, and rests on two facts. tokio's Mutex is
   fair: it goes to the one that has waited longest. And tower-lsp 0.20 polls
   every handler from one buffer_unordered stream, so handlers are taken to
   start in the order of their messages.

   RereadUnderLock, CloseLocked, FifoLock and FirstLoadPublishes are TRUE in
   the code; FALSE is a mutant. LiveHiddenBy is "findings" in the code. *)
EXTENDS Integers, Sequences, FiniteSets

CONSTANTS MaxMessages,      \* opens, changes, closes and hovers
          MaxVersions,      \* texts of one file
          MaxSaves, MaxPanics,
          Hovers,           \* requests that discover the project but touch no buffer
          RereadUnderLock,  \* the repo is read again under publish_lock
          CloseLocked,      \* did_close takes publish_lock
          FifoLock,         \* publish_lock is fair
          FirstLoadPublishes, \* a discovery that stores a repo always publishes
          LiveHiddenBy      \* no live staleness while "findings": the stored
                            \* findings are a load error; "error": there is a
                            \* last_load_error; "failure": it is not of a panic

VARIABLES disk,      \* [v, kind, dirty]: `dirty` if it has findings
          gen,       \* reload_gen
          text,      \* the document store: version of the open text, 0 if closed
          version,   \* the last version of each file's text
          repo,      \* version of the stored repo, 0 for none
          diags,     \* version of the stored findings, 0 for no findings
          live,      \* the stored live staleness
          loadErr,   \* last_load_error: "none", "bad" or "internal"
          failed,    \* the stored findings are a load error
          tasks,     \* running handlers, by message; 0 is the reload
          messages, saves, panics,
          holder,    \* the task that holds publish_lock, or Nobody
          queue,     \* the tasks waiting for it
          shown      \* the last publish for each file

store == <<repo, diags, live, loadErr, failed>>
vars == <<disk, gen, text, version, store, tasks, messages, saves, panics, holder, queue, shown>>

Files == {"a", "b"}
Other(f) == IF f = "a" THEN "b" ELSE "a"
Nobody == -1
Ids == 0..MaxMessages

\* Buffer findings and live staleness, by the repo and the text they are from;
\* text 0 is the saved file.
Nothing == [r |-> 0, t |-> 0]

NoSnap == [v |-> 0, kind |-> "none", dirty |-> FALSE]
Panic == [NoSnap EXCEPT !.kind = "panic"]
Idle == [kind |-> "none", f |-> "none", phase |-> "idle", g |-> 0, snap |-> NoSnap,
         r |-> 0, d |-> 0, buf |-> Nothing, live |-> Nothing]

DiagsOf(snap) == IF snap.kind = "bad" \/ snap.dirty THEN snap.v ELSE 0

Disks(v) == [v : {v}, kind : {"good"}, dirty : BOOLEAN]
            \cup [v : {v}, kind : {"bad", "gone"}, dirty : {FALSE}]

\* The server starts with a project loaded, or with none yet.
Init == /\ disk \in Disks(1)
        /\ gen = 0 /\ messages = 0 /\ saves = 0 /\ panics = 0
        /\ text = [f \in Files |-> 0] /\ version = [f \in Files |-> 0]
        /\ \/ repo = 0 /\ diags = 0
           \/ disk.kind = "good" /\ repo = 1 /\ diags = DiagsOf(disk)
        /\ loadErr = "none" /\ failed = FALSE
        /\ live = IF diags = 0 THEN Nothing ELSE [r |-> 1, t |-> 0]
        /\ tasks = [i \in Ids |-> Idle]
        /\ holder = Nobody /\ queue = <<>>
        /\ shown = [f \in Files |-> [diags |-> diags, live |-> live, buf |-> Nothing]]

---------------------------------------------------------------------------
(* publish_lock. A task that waits has its next phase set already. *)

Acquire == /\ holder = Nobody
           /\ \E n \in 1..Len(queue) :
                /\ FifoLock => n = 1
                /\ holder' = queue[n]
                /\ queue' = SubSeq(queue, 1, n - 1) \o SubSeq(queue, n + 1, Len(queue))
           /\ UNCHANGED <<disk, gen, text, version, store, tasks, messages, saves, panics, shown>>

Holds(i, phase) == tasks[i].phase = phase /\ holder = i
Wait(i) == queue' = Append(queue, i)
Release == holder' = Nobody

---------------------------------------------------------------------------
(* Messages. Each handler runs up to its first wait: get_repo, the lock. *)

Arrive == messages < MaxMessages /\ messages' = messages + 1

NeedRepo(i, task) ==
  IF repo # 0
    THEN tasks' = [tasks EXCEPT ![i] = [task EXCEPT !.phase = "read", !.r = repo]] /\ Wait(i)
    ELSE tasks' = [tasks EXCEPT ![i] = [task EXCEPT !.phase = "load", !.g = gen]] /\ UNCHANGED queue

Edit(f) == /\ Arrive
           /\ version[f] < MaxVersions
           /\ version' = [version EXCEPT ![f] = @ + 1]
           /\ text' = [text EXCEPT ![f] = version[f] + 1]
           /\ NeedRepo(messages', [Idle EXCEPT !.kind = "edit", !.f = f])
           /\ UNCHANGED <<disk, gen, store, saves, panics, holder, shown>>

Close(f) == /\ Arrive
            /\ text[f] # 0
            /\ text' = [text EXCEPT ![f] = 0]
            /\ tasks' = [tasks EXCEPT ![messages'] = [Idle EXCEPT !.kind = "close", !.f = f, !.phase = "close"]]
            /\ IF CloseLocked THEN Wait(messages') ELSE UNCHANGED queue
            /\ UNCHANGED <<disk, gen, version, store, saves, panics, holder, shown>>

Hover == /\ Hovers /\ repo = 0
         /\ Arrive
         /\ NeedRepo(messages', [Idle EXCEPT !.kind = "hover"])
         /\ UNCHANGED <<disk, gen, text, version, store, saves, panics, holder, shown>>

\* A write to the disk and its event.
Save == /\ saves < MaxSaves /\ tasks[0] = Idle
        /\ saves' = saves + 1
        /\ disk' \in Disks(disk.v + 1)
        /\ gen' = gen + 1
        /\ tasks' = [tasks EXCEPT ![0] = [Idle EXCEPT !.kind = "reload", !.phase = "load", !.g = gen + 1]]
        /\ UNCHANGED <<text, version, store, messages, panics, holder, queue, shown>>

---------------------------------------------------------------------------
(* Publishing. *)

\* current_live: none while `hidden`. While `a` is closed it is that of the
\* saved text, so there is none if the findings `d` are empty.
LiveFrom(r, d, hidden) == IF r = 0 \/ hidden \/ (text["a"] = 0 /\ d = 0)
                            THEN Nothing
                            ELSE [r |-> r, t |-> text["a"]]

Hidden(err, loadFailed) == CASE LiveHiddenBy = "findings" -> loadFailed
                             [] LiveHiddenBy = "error" -> err # "none"
                             [] LiveHiddenBy = "failure" -> err = "bad"

BufferOf(r, f) == IF r = 0 \/ text[f] = 0 THEN Nothing ELSE [r |-> r, t |-> text[f]]

\* refresh_live: store the new one, and publish the other file if it changed.
RefreshLive(r, f, new) ==
  /\ live' = new
  /\ shown' = IF new = live
                THEN shown
                ELSE [shown EXCEPT ![Other(f)] = [diags |-> diags, live |-> new, buf |-> BufferOf(r, Other(f))]]

---------------------------------------------------------------------------
(* publish_diagnostics_for, under the lock. *)

ReadBuffer(i) ==
  /\ Holds(i, "read")
  /\ LET f == tasks[i].f
         r == IF RereadUnderLock THEN repo ELSE tasks[i].r
     IN IF r = 0 \/ text[f] = 0
          THEN tasks' = [tasks EXCEPT ![i] = Idle] /\ Release
          ELSE /\ tasks' = [tasks EXCEPT ![i] = [@ EXCEPT !.phase = "live", !.r = r, !.buf = BufferOf(r, f)]]
               /\ UNCHANGED holder
  /\ UNCHANGED <<disk, gen, text, version, store, messages, saves, panics, queue, shown>>

ReadLive(i) ==
  /\ Holds(i, "live")
  /\ LET task == tasks[i]
         new == IF task.f = "a" THEN LiveFrom(task.r, diags, Hidden(loadErr, failed)) ELSE live
     IN /\ RefreshLive(task.r, task.f, new)
        /\ tasks' = [tasks EXCEPT ![i] = [@ EXCEPT !.phase = "publish", !.live = new]]
  /\ UNCHANGED <<disk, gen, text, version, repo, diags, loadErr, failed, messages, saves, panics, holder, queue>>

Publish(i) ==
  /\ Holds(i, "publish")
  /\ shown' = [shown EXCEPT ![tasks[i].f] = [diags |-> diags, live |-> tasks[i].live, buf |-> tasks[i].buf]]
  /\ tasks' = [tasks EXCEPT ![i] = Idle]
  /\ Release
  /\ UNCHANGED <<disk, gen, text, version, store, messages, saves, panics, queue>>

---------------------------------------------------------------------------
(* did_close, under the lock unless CloseLocked is FALSE. *)

MayClose(i, phase) == tasks[i].phase = phase /\ (CloseLocked => holder = i)

CloseReadLive(i) ==
  /\ MayClose(i, "close")
  /\ LET new == LiveFrom(repo, diags, Hidden(loadErr, failed))
     IN /\ IF repo = 0 THEN UNCHANGED <<live, shown>> ELSE RefreshLive(repo, tasks[i].f, new)
        /\ tasks' = [tasks EXCEPT ![i] = [@ EXCEPT !.phase = "closing", !.live = new, !.d = diags]]
  /\ UNCHANGED <<disk, gen, text, version, repo, diags, loadErr, failed, messages, saves, panics, holder, queue>>

ClosePublish(i) ==
  /\ MayClose(i, "closing")
  /\ shown' = [shown EXCEPT ![tasks[i].f] = [diags |-> tasks[i].d, live |-> tasks[i].live, buf |-> Nothing]]
  /\ tasks' = [tasks EXCEPT ![i] = Idle]
  /\ IF CloseLocked THEN Release ELSE UNCHANGED holder
  /\ UNCHANGED <<disk, gen, text, version, store, messages, saves, panics, queue>>

---------------------------------------------------------------------------
(* Loads: the reload, and the discovery of a handler that found no repo. *)

Load(i) ==
  /\ tasks[i].phase = "load"
  /\ \/ /\ tasks' = [tasks EXCEPT ![i] = [@ EXCEPT !.phase = "apply", !.snap = disk]]
        /\ UNCHANGED panics
     \/ /\ panics < MaxPanics /\ panics' = panics + 1
        /\ tasks' = [tasks EXCEPT ![i] = [@ EXCEPT !.phase = "apply", !.snap = Panic]]
  /\ Wait(i)
  /\ UNCHANGED <<disk, gen, text, version, store, messages, saves, holder, shown>>

\* The load is over. An edit goes on to publish its buffer if there is a repo.
Finish(i, r) ==
  /\ Release
  /\ IF tasks[i].kind = "edit" /\ r # 0
       THEN tasks' = [tasks EXCEPT ![i] = [Idle EXCEPT !.kind = "edit", !.f = tasks[i].f,
                                                       !.phase = "read", !.r = r]] /\ Wait(i)
       ELSE tasks' = [tasks EXCEPT ![i] = Idle] /\ UNCHANGED queue

ApplyStore(i) ==
  /\ Holds(i, "apply")
  /\ LET task == tasks[i]
         snap == task.snap
         discovery == i # 0
     IN IF gen # task.g \/ (discovery /\ repo # 0)
          THEN Finish(i, repo) /\ UNCHANGED <<store, shown>>
        ELSE IF snap.kind = "panic"
          THEN loadErr' = "internal" /\ Finish(i, 0) /\ UNCHANGED <<repo, diags, live, failed, shown>>
        ELSE IF snap.kind = "gone" /\ discovery
          THEN Finish(i, 0) /\ UNCHANGED <<store, shown>>
        ELSE
          /\ repo' = CASE snap.kind = "good" -> snap.v [] snap.kind = "bad" -> repo [] snap.kind = "gone" -> 0
          /\ loadErr' = IF snap.kind = "bad" THEN "bad" ELSE "none"
          /\ failed' = (snap.kind = "bad")
          /\ diags' = DiagsOf(snap)
          /\ UNCHANGED shown
          \* The same load error as the stored one: a discovery publishes nothing.
          /\ IF discovery /\ diags' = diags /\ ~(FirstLoadPublishes /\ snap.kind = "good")
               THEN Finish(i, IF snap.kind = "good" THEN repo' ELSE 0) /\ UNCHANGED live
               ELSE /\ live' = LiveFrom(repo', diags', Hidden(loadErr', failed'))
                    /\ tasks' = [tasks EXCEPT ![i] = [@ EXCEPT !.phase = "applied", !.d = diags, !.live = live]]
                    /\ UNCHANGED <<holder, queue>>
  /\ UNCHANGED <<disk, gen, text, version, messages, saves, panics>>

\* Every open buffer, and every file in the old or new findings.
ApplyPublish(i) ==
  /\ Holds(i, "applied")
  /\ LET task == tasks[i]
         listed == diags # 0 \/ task.d # 0 \/ live # Nothing \/ task.live # Nothing
     IN shown' = [f \in Files |->
                    IF text[f] # 0 \/ listed
                      THEN [diags |-> diags, live |-> live, buf |-> BufferOf(repo, f)]
                      ELSE shown[f]]
  /\ Finish(i, IF tasks[i].snap.kind = "good" THEN repo ELSE 0)
  /\ UNCHANGED <<disk, gen, text, version, store, messages, saves, panics>>

---------------------------------------------------------------------------
Next == \/ Acquire
        \/ Save
        \/ Hover
        \/ \E f \in Files : Edit(f) \/ Close(f)
        \/ \E i \in Ids : \/ Load(i) \/ ApplyStore(i) \/ ApplyPublish(i)
                          \/ ReadBuffer(i) \/ ReadLive(i) \/ Publish(i)
                          \/ CloseReadLive(i) \/ ClosePublish(i)

Spec == Init /\ [][Next]_vars

---------------------------------------------------------------------------
AllIdle == \A i \in Ids : tasks[i] = Idle

TypeOK == /\ text \in [Files -> 0..MaxVersions]
          /\ repo \in 0..disk.v /\ diags \in 0..disk.v
          /\ loadErr \in {"none", "bad", "internal"} /\ failed \in BOOLEAN
          /\ holder \in Ids \cup {Nobody}
          /\ \A n \in 1..Len(queue) : queue[n] \in Ids /\ tasks[queue[n]] # Idle
          /\ holder # Nobody => tasks[holder] # Idle
          /\ AllIdle => holder = Nobody /\ queue = <<>>

\* The live staleness of the current texts. A project that does not load has
\* one load error in place of every finding. A panic keeps the findings, or
\* that load error.
LiveNow == LiveFrom(repo, diags, failed)

(* The last publish for an open buffer is computed from its latest text and
   the current repo. *)
LastPublishOpen ==
  AllIdle /\ repo # 0 =>
    \A f \in Files : text[f] # 0 =>
      shown[f] = [diags |-> diags, live |-> LiveNow, buf |-> BufferOf(repo, f)]

(* The last publish after a close is of the saved file: no finding from the
   closed text is left. *)
LastPublishClosed ==
  AllIdle =>
    \A f \in Files : text[f] = 0 /\ version[f] # 0 =>
      shown[f] = [diags |-> diags, live |-> LiveNow, buf |-> Nothing]
=============================================================================

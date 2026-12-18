# crowsnest

Crowsnest is a read-only dashboard for one firstmate home: it shows the captain what the crew is doing and what waits on them.

## Language

### Who does the work

**Worker**:
An agent firstmate starts for a task (ship or scout), shown as a row on the **Workers screen**.
_Avoid_: crewmate, agent, task (a task is the work, the worker is who does it)

**Subagent**:
An agent a **Worker** starts inside its own harness session, for example with Claude's Agent or Task tool. A subagent is not a **Worker**: firstmate does not start or track it.
_Avoid_: child agent, sub-worker

**Second mate's worker**:
A **Worker** in a second mate's home rather than this one. It is distinct from a **Subagent**, and is shown apart from this home's workers once a second mate exists.
_Avoid_: child (alone), subagent

### What the captain looks at

**Fleet**:
This home's live **Workers** plus its backlog (queued, held and recently done items), the scout reports waiting for the captain, and the projects they belong to. Monitors (watchers, Lavish boards) and other firstmate homes are not part of it.
_Avoid_: crew, roster (the roster is a view of the workers)

**Workers screen**:
The screen that lists every **Worker** of the **Fleet**, most urgent first, with each worker's running **Subagents** under it.
_Avoid_: roster screen, main view

**Fleet screen**:
The screen that shows the **Fleet** by project: how many **Workers** and backlog items each project has, then what waits on the captain, what is queued, and what was recently done.
_Avoid_: backlog view, overview

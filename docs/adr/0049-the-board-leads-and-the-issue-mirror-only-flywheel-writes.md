# The board is the store of record, and the Issue mirror is a copy that only Flywheel writes

Decided on 2026-11-27 (issue #2091, part of #2111): the owner agreed to the three recommendations. This record says what is built (issue #2118). It extends [ADR 0002](0002-repo-holds-code-knowledge-board-holds-work.md): the board holds work, and the forge holds a copy.

## Context

Every repository that keeps its work in GitHub Issues cites issue numbers: `Refs #N`, decisions, commits. A Story with no issue has no `#N` to cite. Flywheel keeps work on a local board, and a project may have no forge at all.

GitHub gives Flywheel a small write budget, shared with the developer's agents. A person can also edit a mirrored issue, or open a new one.

## Decision

- **The board is the store of record.** A project may turn the mirror on. It is off by default, and a project with no GitHub remote has none.
- **Only accepted records are copied.** A Milestone becomes a forge milestone. An Epic becomes an issue, and its Stories are sub-issues of it. One `flywheel:<state>` label follows the state. The criteria are a checklist in the body. Shaping records, Proposals, Tasks, Rounds and sessions are never copied.
- **Flywheel closes the issue.** A Done Epic and a Merged Story close as completed. A Dropped record closes as not planned.
- **The board never waits on the forge.** A planner compares the board with what the forge holds (`mirror_synced`) and queues the writes owed in an outbox. The tick makes them one at a time, at least 1 s apart, and never holds the board lock while it calls `gh`. A failed write keeps its row and is tried again.
- **A create is made once.** The body ends with a marker, `<!-- flywheel:<record id> -->`. A create that was tried before is looked up by its marker first.
- **The board owns** the title, the text Flywheel wrote, the open or closed state, the state label, the parent and the milestone. **The forge owns** comments, assignees, reactions and every other label.
- **An edit to a board-owned field is put back.** Flywheel writes the board's value, posts one comment that says why, and files the edit in Triage as an Amend Proposal (a Retire for a close, an Amend for a reopen). The Proposal is filed first, so a put-back that fails loses nothing. A forge that does not name an issue's parent is never read as "no parent".
- **Accepting an edit follows the issue.** An accepted Story Amend rewrites the title, or the description in the `## Description` section. The mirror then writes it to the issue. The criteria, the state, the milestone and the parent are not changed by it.
- **The poll costs the forge little.** It sends the last ETag, so a quiet forge answers 304. It follows up to five pages of 100. A read that stops at the limit keeps no ETag and continues from the newest issue it saw.
- **An issue Flywheel did not create is an Intake Proposal.** Nothing writes it to the board until the developer accepts. A rejected one gets a comment with the reason and a close as not planned.
- **GitHub notifies and never acts.** Flywheel comments only when a record waits on the developer. A comment written on GitHub never reaches an agent.
- **Automated acts are the system actor's,** never the developer's.

## Rejected alternatives

- **GitHub as the record.** Offline use breaks, every board read is a network call, and Proposals, criteria and Rounds have no home there.
- **A split, with Epics on GitHub and Stories on the board.** One tree would have two records.
- **Letting a GitHub edit change the board.** A running Story runs on what its record says. A changed body would be a judged-on change that nobody accepted.

## Consequences

- A rename of a Milestone on the board creates a new forge milestone. The old one stays, empty.
- A Story gets a `#N` for commits and decisions as soon as its outbox empties.
- One real run against a scratch repository is still owed. It is the owner's call, because it writes real issues.

## Known deviations

None.

## Enforced by

- `packages/core/tests/issue_mirror.rs` `the_mirror_is_off_by_default_and_a_project_writes_nothing` `an_epic_with_two_stories_costs_one_label_one_milestone_and_five_writes` `writes_are_serial_and_spaced` `a_failed_write_stays_queued_and_is_retried`
- `packages/core/tests/issue_mirror_ownership.rs` `a_create_made_but_never_stored_is_found_again_and_not_made_twice` `a_retitle_on_github_is_put_back_explained_and_filed_in_triage` `what_github_owns_is_never_touched`
- `packages/core/tests/issue_mirror_milestones.rs` `a_milestone_is_made_once_and_its_epic_and_story_are_put_in_it` `a_milestone_changed_on_github_is_put_back_and_filed_in_triage` `a_story_moved_to_another_parent_on_github_goes_back_under_its_epic` `a_forge_that_does_not_name_the_parent_is_not_read_as_having_none`
- `packages/core/tests/issue_mirror_amend.rs` `a_reopen_on_github_of_a_closed_record_is_closed_again_and_filed_in_triage` `an_accepted_story_retitle_changes_the_board_and_the_issue_follows`
- `packages/core/tests/issue_mirror_paging.rs` `more_than_one_read_of_issues_changed_are_all_taken_in_and_a_quiet_forge_then_costs_nothing`
- `packages/core/tests/issue_forge_gh.rs` `the_adapter_makes_each_write_with_the_arguments_gh_expects` `a_poll_follows_pages_and_reads_milestone_and_parent`
- `packages/core/tests/issue_mirror_intake.rs` `an_outside_issue_is_filed_in_triage_with_no_body_and_nothing_is_written` `rejecting_closes_the_issue_as_not_planned_with_the_reason_once`
- `packages/core/tests/issue_mirror_notices.rs` `a_story_in_review_gets_one_comment_that_mentions_the_developer` `a_comment_never_reaches_a_context_packet`

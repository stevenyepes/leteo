import type { AgentWorktree } from '../lib/scan';

/** How many ignored files a table row names before it counts the rest. */
const BRIEF_COUNT = 3;

interface WorktreeDetailsProps {
  worktree: AgentWorktree;
  /** Names only the first ignored files and counts the rest; the review sheet names all. */
  brief?: boolean;
}

/*
 * What removing an agent worktree keeps and what it loses: its branch and unpushed commits
 * stay in the main repository, but git deletes ignored files without a word, so they are
 * named here before the user agrees (D315).
 */
export function WorktreeDetails({ worktree, brief = false }: WorktreeDetailsProps) {
  const { branch, unpushed, ignored } = worktree;
  const named = brief ? ignored.slice(0, BRIEF_COUNT) : ignored;
  const more = ignored.length - named.length;
  return (
    <div className="worktree-details">
      {branch !== null ? (
        <p>
          Branch <span className="mono">{branch}</span> is kept
          {unpushed ? `, with ${unpushed} ${unpushed === 1 ? 'commit' : 'commits'} not pushed` : ''}
          .
        </p>
      ) : unpushed !== null ? (
        <p>No branch checked out (detached HEAD).</p>
      ) : null}
      {ignored.length > 0 ? (
        <div className="worktree-details__loses">
          <p>Also deletes ignored files that git does not keep:</p>
          <ul>
            {named.map((path) => (
              <li key={path} className="mono">
                {path}
              </li>
            ))}
            {more > 0 ? <li>and {more} more, listed when you review the Plan</li> : null}
          </ul>
        </div>
      ) : null}
    </div>
  );
}

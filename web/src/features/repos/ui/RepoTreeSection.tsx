import { ChevronRight, File, Folder } from "lucide-react";
import { Link } from "@tanstack/react-router";
import type { TreeEntry } from "../git-client";

/** Join a directory base path with a child name (root base = ""). */
function joinPath(base: string, name: string): string {
  return base ? `${base}/${name}` : name;
}

function TreeRow({
  entry,
  repoId,
  preview,
  basePath,
  onNavigate,
}: {
  entry: TreeEntry;
  repoId: string;
  preview: boolean;
  basePath: string;
  onNavigate: (path: string) => void;
}) {
  const fullPath = joinPath(basePath, entry.name);

  if (entry.type === "tree") {
    // Folders navigate into the sub-tree (client-side path state on the
    // detail page re-reads the tree at `fullPath`).
    return (
      <button
        type="button"
        onClick={() => onNavigate(fullPath)}
        className="flex w-full items-center gap-2 border-b border-border px-3 py-2 text-left text-sm last:border-b-0 hover:bg-muted/50"
      >
        <Folder className="h-4 w-4 shrink-0 text-blue-400" />
        <span className="font-medium">{entry.name}</span>
      </button>
    );
  }

  return (
    <Link
      to="/repos/$repoId/blob/$"
      params={{ repoId, _splat: fullPath }}
      search={preview ? { preview: "repositories" } : undefined}
      className="flex items-center gap-2 border-b border-border px-3 py-2 text-sm last:border-b-0 hover:bg-muted/50"
    >
      <File className="h-4 w-4 shrink-0 text-muted-foreground" />
      <span>{entry.name}</span>
    </Link>
  );
}

/**
 * Path breadcrumb. `root` and every intermediate segment are clickable so the
 * user can jump back up; the final (current) segment is inert. Rendered only
 * when inside a sub-directory so the root view is unchanged.
 */
function Breadcrumb({
  basePath,
  onNavigate,
}: {
  basePath: string;
  onNavigate: (path: string) => void;
}) {
  const segments = basePath.split("/").filter(Boolean);

  return (
    <nav className="mb-2 flex flex-wrap items-center gap-1 text-sm text-muted-foreground">
      <button
        type="button"
        onClick={() => onNavigate("")}
        className="hover:text-foreground"
      >
        root
      </button>
      {segments.map((seg, i) => {
        const target = segments.slice(0, i + 1).join("/");
        const isLast = i === segments.length - 1;
        return (
          <span key={target} className="flex items-center gap-1">
            <ChevronRight className="h-3 w-3 shrink-0" />
            {isLast ? (
              <span className="font-medium text-foreground">{seg}</span>
            ) : (
              <button
                type="button"
                onClick={() => onNavigate(target)}
                className="hover:text-foreground"
              >
                {seg}
              </button>
            )}
          </span>
        );
      })}
    </nav>
  );
}

export function RepoTreeSection({
  entries,
  isLoading,
  repoId,
  preview = false,
  basePath,
  onNavigate,
}: {
  entries: TreeEntry[] | undefined;
  isLoading: boolean;
  repoId: string;
  preview?: boolean;
  basePath: string;
  onNavigate: (path: string) => void;
}) {
  const inSubdir = basePath !== "";

  if (isLoading) {
    return (
      <div className="mt-8">
        {inSubdir && <Breadcrumb basePath={basePath} onNavigate={onNavigate} />}
        <div className="rounded-lg border border-border">
          {["sk-1", "sk-2", "sk-3", "sk-4", "sk-5"].map((key) => (
            <div
              key={key}
              className="flex items-center gap-2 border-b border-border px-3 py-2 last:border-b-0"
            >
              <div className="h-4 w-4 animate-pulse rounded bg-muted" />
              <div className="h-4 w-32 animate-pulse rounded bg-muted" />
            </div>
          ))}
        </div>
      </div>
    );
  }

  const isEmpty = !entries || entries.length === 0;

  // At the root, an empty tree renders nothing (matches prior behaviour). In a
  // sub-directory we still render the breadcrumb so the user can navigate back.
  if (isEmpty && !inSubdir) return null;

  return (
    <div className="mt-8">
      {inSubdir && <Breadcrumb basePath={basePath} onNavigate={onNavigate} />}
      {isEmpty ? (
        <p className="text-sm text-muted-foreground">This folder is empty.</p>
      ) : (
        <div className="overflow-hidden rounded-lg border border-border">
          {entries.map((entry) => (
            <TreeRow
              key={entry.name}
              entry={entry}
              repoId={repoId}
              preview={preview}
              basePath={basePath}
              onNavigate={onNavigate}
            />
          ))}
        </div>
      )}
    </div>
  );
}

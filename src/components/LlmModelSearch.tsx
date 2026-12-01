import { useEffect, useId, useMemo, useRef, useState } from "react";
import clsx from "clsx";
import { ArrowLeft, Check, RefreshCw, Search } from "lucide-react";
import { formatPrice } from "../lib/format";
import { filterLlmModels, useLlmModels } from "../store/llmModels";
import { Button, IconButton } from "./ui/Button";
import { Spinner } from "./ui/misc";

/**
 * Searchable list of OpenRouter models for a dropdown: arrow keys move, Enter picks. A query
 * that looks like a model id ("vendor/model") can be used even when it isn't in the list.
 */
export function LlmModelSearch({ value, onPick, onBack }: { value: string; onPick: (id: string) => void; onBack: () => void }) {
  const models = useLlmModels((s) => s.models);
  const error = useLlmModels((s) => s.error);
  const load = useLlmModels((s) => s.load);
  const [query, setQuery] = useState("");
  const [active, setActive] = useState(0);
  const listRef = useRef<HTMLDivElement>(null);
  const listId = useId();

  useEffect(() => load(), [load]);
  const list = useMemo(() => filterLlmModels(models ?? [], query), [models, query]);
  const typed = query.trim();
  const custom = typed.includes("/") && !list.some((m) => m.id === typed) ? typed : null;
  const ids = [...list.map((m) => m.id), ...(custom ? [custom] : [])];

  // Start on the current model; a new query starts at the top.
  useEffect(() => {
    setActive(query.trim() ? 0 : Math.max(0, list.findIndex((m) => m.id === value)));
  }, [query, models]);

  useEffect(() => {
    listRef.current?.querySelector(`[data-index="${active}"]`)?.scrollIntoView({ block: "nearest" });
  }, [active]);

  const onKeyDown = (e: React.KeyboardEvent) => {
    if (e.key === "ArrowDown" || e.key === "ArrowUp") {
      e.preventDefault();
      e.stopPropagation();
      if (ids.length) setActive((i) => (i + (e.key === "ArrowDown" ? 1 : -1) + ids.length) % ids.length);
    } else if (e.key === "Enter") {
      e.preventDefault();
      if (ids[active]) onPick(ids[active]);
    }
  };

  return (
    <div className="flex flex-col">
      <div className="flex items-center gap-1 border-b border-line pb-1">
        <IconButton label="Back" size="xs" onClick={onBack}>
          <ArrowLeft className="size-3.5" />
        </IconButton>
        <div className="relative flex-1">
          <Search className="pointer-events-none absolute top-1/2 left-2 size-3.5 -translate-y-1/2 text-faint" />
          <input
            data-autofocus
            autoFocus
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            onKeyDown={onKeyDown}
            placeholder="Search models…"
            spellCheck={false}
            role="combobox"
            aria-label="Search language models"
            aria-expanded
            aria-controls={listId}
            aria-activedescendant={ids[active] ? `${listId}-${active}` : undefined}
            className="h-7 w-full bg-transparent pr-2 pl-7 text-[13px] outline-none placeholder:text-faint"
          />
        </div>
      </div>
      <div ref={listRef} id={listId} role="listbox" aria-label="Language models" className="max-h-72 overflow-y-auto pt-1">
        {models == null ? (
          <div className="flex justify-center py-5">
            <Spinner />
          </div>
        ) : error ? (
          <div className="space-y-2 px-2.5 py-3 text-[12.5px] text-danger">
            <div>Couldn't load the model list: {error}</div>
            <Button size="sm" icon={<RefreshCw className="size-3" />} onClick={() => load(true)}>
              Retry
            </Button>
          </div>
        ) : !ids.length ? (
          <div className="px-2.5 py-4 text-center text-[12.5px] text-muted">No models match. Type a full id like vendor/model to use one anyway.</div>
        ) : null}
        {list.map((m, i) => (
          <Option key={m.id} id={`${listId}-${i}`} index={i} active={i === active} selected={m.id === value} onHover={setActive} onPick={() => onPick(m.id)}>
            <span className="min-w-0 flex-1">
              <span className="block truncate font-medium">{m.name}</span>
              <span className="block truncate font-mono text-[11px] text-faint">{m.id}</span>
            </span>
            <span className="shrink-0 text-right text-[11px] text-muted tabular-nums" title="USD per million tokens, in / out">
              {formatPrice(m.promptPrice)} / {formatPrice(m.completionPrice)}
            </span>
          </Option>
        ))}
        {custom && (
          <Option
            id={`${listId}-${list.length}`}
            index={list.length}
            active={active === list.length}
            selected={custom === value}
            onHover={setActive}
            onPick={() => onPick(custom)}
          >
            <span className="min-w-0 flex-1 truncate">
              Use <span className="font-mono">{custom}</span>
            </span>
          </Option>
        )}
      </div>
    </div>
  );
}

function Option({
  id,
  index,
  active,
  selected,
  onHover,
  onPick,
  children,
}: {
  id: string;
  index: number;
  active: boolean;
  selected: boolean;
  onHover: (i: number) => void;
  onPick: () => void;
  children: React.ReactNode;
}) {
  return (
    <div
      id={id}
      data-index={index}
      role="option"
      aria-selected={selected}
      onMouseMove={() => !active && onHover(index)}
      // keep focus in the search field
      onMouseDown={(e) => e.preventDefault()}
      onClick={onPick}
      className={clsx("flex cursor-default items-center gap-2 rounded-md px-2 py-1.5 text-[12.5px]", active && "bg-hover")}
    >
      <Check className={clsx("size-3.5 shrink-0 text-accent", !selected && "invisible")} />
      {children}
    </div>
  );
}

import { Sidebar } from "./components/Sidebar";
import { Toasts } from "./components/Toasts";
import { DropOverlay } from "./components/DropOverlay";
import { ConnectLinkDialog } from "./components/ConnectLinkDialog";
import { MoodleDialog } from "./components/MoodleDialog";
import { SearchPalette } from "./components/SearchPalette";
import { ShortcutsHelp } from "./components/ShortcutsHelp";
import { Onboarding } from "./components/Onboarding";
import { LibraryView } from "./views/LibraryView";
import { RecordingView } from "./views/RecordingView";
import { TopicsView } from "./views/TopicsView";
import { NotesView } from "./views/NotesView";
import { TasksView } from "./views/TasksView";
import { useTodayClock } from "./store/today";
import { AskLibraryView } from "./views/AskLibraryView";
import { ModelsView } from "./views/ModelsView";
import { SettingsView } from "./views/SettingsView";
import { useApp } from "./store/app";
import {
  useBackendEvents,
  useFileDrop,
  useGlobalShortcuts,
  useHardwareProfile,
  useInitialLoad,
  useNarrowWindow,
  useTheme,
} from "./hooks/useAppEffects";

function CurrentView() {
  const route = useApp((s) => s.route);
  switch (route.name) {
    case "library":
      return <LibraryView />;
    case "recording":
      return <RecordingView key={route.id} id={route.id} />;
    case "topics":
      return <TopicsView initialTag={route.tag} />;
    case "notes":
      return <NotesView />;
    case "tasks":
      return <TasksView focus={route.focus} />;
    case "ask":
      return <AskLibraryView />;
    case "models":
      return <ModelsView />;
    case "settings":
      return <SettingsView />;
  }
}

export default function App() {
  useInitialLoad();
  useHardwareProfile();
  useBackendEvents();
  useTheme();
  useNarrowWindow();
  useFileDrop();
  useGlobalShortcuts();
  useTodayClock();

  // the sidebar opened over a narrow window: the page behind it can't be reached, by pointer or Tab
  const sidebarOver = useApp((s) => s.narrow && s.narrowSidebarOpen);

  return (
    <div className="flex h-full bg-canvas text-fg">
      <Sidebar />
      <main inert={sidebarOver} className="flex min-w-0 flex-1 flex-col">
        <CurrentView />
      </main>
      <SearchPalette />
      <ConnectLinkDialog />
      <MoodleDialog />
      <ShortcutsHelp />
      <Onboarding />
      <DropOverlay />
      <Toasts />
    </div>
  );
}

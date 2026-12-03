import { create } from "zustand";
import { api, errText } from "../ipc";
import type { IndexProgress, ProjectDetail, ProjectSummary } from "../types";

interface WorkspaceStore {
  projects: ProjectSummary[];
  selectedId: string | null;
  detail: ProjectDetail | null;
  progress: IndexProgress | null;
  error: string | null;
  loadProjects: () => Promise<void>;
  select: (id: string | null) => Promise<void>;
  refreshDetail: () => Promise<void>;
  setProgress: (p: IndexProgress | null) => void;
  setError: (e: unknown) => void;
}

export const useWorkspace = create<WorkspaceStore>((set, get) => ({
  projects: [],
  selectedId: null,
  detail: null,
  progress: null,
  error: null,
  loadProjects: async () => {
    try {
      const projects = await api.projectList();
      set({ projects });
      if (!get().selectedId && projects[0]) await get().select(projects[0].id);
    } catch (e) {
      get().setError(e);
    }
  },
  select: async (id) => {
    set({ selectedId: id, detail: null });
    if (id) await get().refreshDetail();
  },
  refreshDetail: async () => {
    const id = get().selectedId;
    if (!id) return;
    try {
      const detail = await api.projectGet(id);
      if (get().selectedId === id) set({ detail });
    } catch (e) {
      get().setError(e);
    }
  },
  setProgress: (progress) => set({ progress }),
  setError: (e) => set({ error: e == null ? null : errText(e) }),
}));

import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { RouterProvider } from "@tanstack/react-router";
import { useState } from "react";
import { I18nProvider } from "../lib/i18n/I18nProvider";
import { TaskEventBridge } from "../lib/ipc/TaskEventBridge";
import { createAppRouter } from "./router/router";

export function App({ initialEntries }: { initialEntries?: string[] }) {
  const [queryClient] = useState(
    () =>
      new QueryClient({
        defaultOptions: { queries: { staleTime: 15_000, retry: false } },
      }),
  );
  const [router] = useState(() => createAppRouter(initialEntries));
  return (
    <I18nProvider>
      <QueryClientProvider client={queryClient}>
        <TaskEventBridge />
        <RouterProvider router={router} />
      </QueryClientProvider>
    </I18nProvider>
  );
}

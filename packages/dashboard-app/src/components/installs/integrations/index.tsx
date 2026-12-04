import { useState } from "react";
import { Button } from "@/components/ui/button";
import * as Icon from "@/components/svg/icons";

type Integration = {
  id: string;
  title: string;
  background?: {
    color: string;
    image: string;
  };
  description?: string;
};

export default function IntegrationCard({
  integration,
  enabled,
  toggleSwitch,
}: {
  integration: Integration;
  enabled: boolean;
  toggleSwitch: () => void;
}) {
  const integrationId = integration.id.split(".")[1];
  const [iconMissing, setIconMissing] = useState(false);

  return (
    <div className="relative col-span-1 flex max-w-xs flex-col gap-4 overflow-hidden rounded-lg border border-black/10 p-4 pt-6 dark:border-white/10">
      <img
        alt=""
        aria-hidden="true"
        src={`/images/integrations/bg/${integrationId}.svg`}
        className="pointer-events-none absolute right-0 bottom-1/2 left-0 h-full w-full object-cover select-none"
      />
      <div className="relative z-10 flex flex-col items-center text-center">
        <h3 className="rounded px-2 py-0.5 text-xl font-bold text-white drop-shadow-sm">
          {integration.title}
        </h3>
        {iconMissing ? (
          <div className="flex h-40 w-40 items-center justify-center">
            <div className="flex h-28 w-28 items-center justify-center rounded-3xl bg-zinc-800 text-white shadow-md">
              <Icon.Prompt size={56} />
            </div>
          </div>
        ) : (
          <img
            alt=""
            className="h-40 w-40"
            src={`/images/integrations/icons/${integrationId}.png`}
            onError={() => setIconMissing(true)}
          />
        )}
      </div>
      <p className="text-black/50 dark:text-white/50 self-center text-center flex-auto">
        {integration.description}
      </p>
      {enabled === true ? (
        <Button
          onClick={toggleSwitch}
          variant={"outline"}
          className="group text-black/50 hover:text-black"
        >
          <span className="inline-block group-hover:hidden">Enabled</span>
          <span className="hidden group-hover:inline-block">Disable</span>
        </Button>
      ) : (
        <Button onClick={toggleSwitch} variant={"default"}>
          Enable
        </Button>
      )}
    </div>
  );
}

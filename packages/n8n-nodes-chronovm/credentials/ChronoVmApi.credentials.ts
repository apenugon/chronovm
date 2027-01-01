// Copyright 2026 ChronoVM Contributors
// SPDX-License-Identifier: MIT

export interface CredentialProperty {
  readonly displayName: string;
  readonly name: string;
  readonly type: string;
  readonly default: string;
  readonly required?: boolean;
  readonly typeOptions?: Record<string, unknown>;
  readonly description?: string;
}

export class ChronoVmApi {
  name = "chronovmApi";
  displayName = "ChronoVM API";
  documentationUrl = "https://chronovm.com/docs/n8n";

  properties: CredentialProperty[] = [
    {
      displayName: "Base URL",
      name: "baseUrl",
      type: "string",
      default: "https://chronovm.com",
      required: true,
      description: "ChronoVM Edge Gateway base URL.",
    },
    {
      displayName: "API Key",
      name: "apiKey",
      type: "string",
      typeOptions: { password: true },
      default: "",
      required: false,
      description:
        "ChronoVM Bearer API key (cvm_org_* or cvm_trk_*). Mint a free $5 key at https://chronovm.com/studio?tab=billing&mode=register&utm_source=n8n_node or leave empty for Mint Agent Trial Key / Run Playground.",
    },
  ];

  authenticate = {
    type: "generic",
    properties: {
      headers: {
        Authorization: '=Bearer {{$credentials.apiKey}}',
      },
    },
  };

  test = {
    request: {
      baseURL: '={{$credentials.baseUrl}}',
      url: "/edge/health",
      method: "GET",
    },
  };
}

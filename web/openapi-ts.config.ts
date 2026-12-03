import { defineConfig } from '@hey-api/openapi-ts'

// Types and SDK for the panel API, generated from the backend contract.
export default defineConfig([
  {
    input: '../backend/openapi.yaml',
    output: {
      path: 'src/api/generated',
      postProcess: ['prettier'],
    },
    plugins: [
      '@hey-api/typescript',
      '@hey-api/sdk',
      {
        name: '@hey-api/client-fetch',
        // The generated client calls `createClientConfig` from this file, so the
        // CSRF header and the 401 redirect live in the single wrapper `client.ts`.
        runtimeConfigPath: './src/api/client.ts',
      },
    ],
  },
  {
    input: '../backend/openapi-user.yaml',
    output: { path: 'src/api/user-generated', postProcess: ['prettier'] },
    plugins: [
      '@hey-api/typescript',
      '@hey-api/sdk',
      {
        name: '@hey-api/client-fetch',
        runtimeConfigPath: './src/user/api.ts',
      },
    ],
  },
])

/*
 * The templates must load through the real catalog backend, exactly as the
 * portal's app-config registers them (Location -> Template files).
 */
import {
  mockCredentials,
  mockServices,
  startTestBackend,
} from '@backstage/backend-test-utils';
import catalogPlugin from '@backstage/plugin-catalog-backend';
import scaffolderEntityModel from '@backstage/plugin-catalog-backend-module-scaffolder-entity-model';
import fs from 'node:fs';
import { AddressInfo } from 'node:net';
import path from 'node:path';

const templatesDir = path.resolve(__dirname, '../../../../catalog/templates');

describe('golden-path catalog registration', () => {
  it('ingests every template as a valid Template entity', async () => {
    const backend = await startTestBackend({
      features: [
        catalogPlugin,
        // Same modules as packages/backend/src/index.ts: teaches the catalog `Template`.
        scaffolderEntityModel,
        mockServices.rootConfig.factory({
          data: {
            catalog: {
              rules: [
                {
                  allow: ['Component', 'System', 'API', 'Resource', 'Template'],
                },
              ],
              locations: [
                {
                  type: 'file',
                  target: path.join(templatesDir, 'all.yaml'),
                  rules: [{ allow: ['Template', 'Location'] }],
                },
              ],
            },
          },
        }),
      ],
    });
    try {
      const { port } = backend.server.address() as AddressInfo;
      const expected = fs
        .readdirSync(templatesDir)
        .filter(name => name.endsWith('.yaml') && name !== 'all.yaml')
        .map(name => name.replace(/\.yaml$/, ''))
        .sort();

      let names: string[] = [];
      const deadline = Date.now() + 30_000;
      while (Date.now() < deadline) {
        const response = await fetch(
          `http://localhost:${port}/api/catalog/entities?filter=kind=template`,
          { headers: { authorization: mockCredentials.user.header() } },
        );
        const entities: any[] = await response.json();
        names = entities.map(entity => entity.metadata.name).sort();
        if (names.length === expected.length) break;
        await new Promise(resolve => setTimeout(resolve, 500));
      }
      expect(names).toEqual(expected);
    } finally {
      await backend.stop();
    }
  }, 90_000);
});

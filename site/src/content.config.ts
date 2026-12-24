import { docsLoader, i18nLoader } from '@astrojs/starlight/loaders';
import { docsSchema, i18nSchema } from '@astrojs/starlight/schema';
import { defineCollection } from 'astro:content';

export const collections = {
  docs: defineCollection({ loader: docsLoader(), schema: docsSchema() }),
  // Os textos da busca, que o Starlight ainda não traz em português.
  i18n: defineCollection({ loader: i18nLoader(), schema: i18nSchema() }),
};

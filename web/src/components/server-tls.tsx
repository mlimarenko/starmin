import { useQuery } from '@tanstack/react-query'

import { serverTls } from '@/api/endpoints'
import type { AcmeProviderView, CertificateView } from '@/api/endpoints'
import { LocalDataTable } from '@/components/table/controls'
import { useI18n } from '@/i18n/provider'
import { formatDateTime } from '@/lib/format'

function CertificateTable({ certificates }: { certificates: CertificateView[] }) {
  const { t } = useI18n()
  return (
    <section className="flex min-w-0 flex-col gap-2">
      <h2 className="text-sm font-medium">{t('server.tlsMetadata.certificates')}</h2>
      <p className="text-sm text-muted-foreground">{t('server.tlsMetadata.certificatesHint')}</p>
      <LocalDataTable
        data={certificates}
        rowKey={(certificate) => certificate.id}
        emptyMessage={t('server.tlsMetadata.noCertificates')}
        columns={[
          { id: 'issuer', header: t('server.tlsMetadata.issuer') },
          {
            id: 'subjectAlternativeNames',
            header: t('server.tlsMetadata.subjectAlternativeNames'),
            dataType: 'string-array',
            accessor: (certificate) => certificate.subjectAlternativeNames,
            cell: (certificate) => (
              <span className="break-all">{certificate.subjectAlternativeNames.join(', ')}</span>
            ),
          },
          {
            id: 'notValidBefore',
            header: t('server.tlsMetadata.notValidBefore'),
            dataType: 'date',
            cell: (certificate) => formatDateTime(certificate.notValidBefore),
          },
          {
            id: 'notValidAfter',
            header: t('server.tlsMetadata.notValidAfter'),
            dataType: 'date',
            cell: (certificate) => formatDateTime(certificate.notValidAfter),
          },
        ]}
      />
    </section>
  )
}

function AcmeTable({ providers }: { providers: AcmeProviderView[] }) {
  const { t } = useI18n()
  return (
    <section className="flex min-w-0 flex-col gap-2">
      <h2 className="text-sm font-medium">{t('server.tlsMetadata.acmeProviders')}</h2>
      <p className="text-sm text-muted-foreground">{t('server.tlsMetadata.acmeHint')}</p>
      <LocalDataTable
        data={providers}
        rowKey={(provider) => provider.id}
        emptyMessage={t('server.tlsMetadata.noAcmeProviders')}
        columns={[
          { id: 'description', header: t('server.tlsMetadata.description') },
          {
            id: 'challengeType',
            header: t('server.tlsMetadata.challengeType'),
            cell: (provider) => t('server.tlsMetadata.challengeTypes.' + provider.challengeType),
          },
          {
            id: 'renewBefore',
            header: t('server.tlsMetadata.renewBefore'),
            cell: (provider) => t('server.tlsMetadata.renewValues.' + provider.renewBefore),
          },
          {
            id: 'reuseKey',
            header: t('server.tlsMetadata.reuseKey'),
            dataType: 'boolean',
            filterLabel: (value) => t(value === 'true' ? 'common.yes' : 'common.no'),
          },
        ]}
      />
    </section>
  )
}

export function ServerTls() {
  const { t } = useI18n()
  const tls = useQuery({ queryKey: ['server', 'tls'], queryFn: serverTls, retry: false })
  return (
    <section className="flex min-w-0 flex-col gap-4">
      <div className="flex flex-col gap-1">
        <h1 className="text-lg font-semibold tracking-tight">{t('server.tlsMetadata.title')}</h1>
        <p className="text-sm text-muted-foreground">{t('server.tlsMetadata.readOnlyHint')}</p>
      </div>
      {tls.isPending ? (
        <p role="status" className="text-sm text-muted-foreground">
          {t('common.loading')}
        </p>
      ) : tls.isError ? (
        <p role="alert" className="text-sm text-destructive">
          {t('server.tlsMetadata.readError')}
        </p>
      ) : (
        <>
          <CertificateTable certificates={tls.data.certificates} />
          <AcmeTable providers={tls.data.acmeProviders} />
        </>
      )}
    </section>
  )
}

import { useQuery } from '@tanstack/react-query'

import { serverCluster } from '@/api/endpoints'
import { ErrorState, LoadingState } from '@/components/data-state'
import { LocalDataTable } from '@/components/table/controls'
import { useI18n } from '@/i18n/provider'
import { formatDateTime } from '@/lib/format'

export function ServerCluster() {
  const { t } = useI18n()
  const cluster = useQuery({
    queryKey: ['server', 'cluster'],
    queryFn: serverCluster,
    retry: false,
  })
  return (
    <section className="flex min-w-0 flex-col gap-4">
      <div className="flex flex-col gap-1">
        <h2 className="text-base font-semibold">{t('server.cluster.title')}</h2>
        <p className="text-sm text-muted-foreground">{t('server.cluster.readOnlyHint')}</p>
      </div>
      {cluster.isPending ? <LoadingState /> : null}
      {cluster.isError ? (
        <ErrorState error={cluster.error} onRetry={() => void cluster.refetch()} />
      ) : null}
      {cluster.isSuccess ? (
        <LocalDataTable
          data={cluster.data.nodes}
          rowKey={(node) => String(node.nodeId)}
          emptyMessage={t('server.cluster.empty')}
          columns={[
            { id: 'nodeId', header: t('server.cluster.nodeId'), dataType: 'number' },
            { id: 'hostname', header: t('server.cluster.hostname') },
            {
              id: 'lastRenewal',
              header: t('server.cluster.lastRenewal'),
              dataType: 'date',
              cell: (node) => formatDateTime(node.lastRenewal),
            },
            {
              id: 'status',
              header: t('server.cluster.status'),
              filterLabel: (value) => t('server.cluster.statuses.' + value),
            },
          ]}
        />
      ) : null}
    </section>
  )
}
